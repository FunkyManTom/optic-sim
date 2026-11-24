//! Optical materials: complex refractive index n(λ) + i k(λ), optional uniaxial
//! birefringence, optional bulk absorption, optional thermal properties.
//!
//! All dispersion formulas take the vacuum wavelength in micrometres.
//! Every built-in entry lists its literature source; coefficients are the published ones.

use crate::math::{C64, c, interp};
use serde::{Deserialize, Serialize};

/// Photon energy in eV for a vacuum wavelength in µm.
pub fn ev_from_um(wl_um: f64) -> f64 {
    1.239_841_984 / wl_um
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "model", rename_all = "snake_case")]
pub enum Dispersion {
    /// Wavelength-independent complex index.
    Constant { n: f64, #[serde(default)] k: f64 },
    /// n² = A + Σ Bᵢ λ² / (λ² − Cᵢ), Cᵢ in µm² (A = 1 for the classic Sellmeier form).
    Sellmeier { #[serde(default = "one")] a: f64, b: Vec<f64>, c: Vec<f64> },
    /// n = A + B/λ² + C/λ⁴ (λ in µm). Only appropriate inside its fitted range.
    Cauchy { a: f64, b: f64, #[serde(default)] c: f64 },
    /// Lorentz–Drude model (Rakić et al. 1998 parameterisation), energies in eV,
    /// time convention e^{-iωt} so Im ε ≥ 0 for absorbing media.
    DrudeLorentz { wp: f64, f0: f64, g0: f64, osc: Vec<[f64; 3]> },
    /// Tabulated n,k vs wavelength (µm), linearly interpolated, clamped outside range.
    Tabulated { wl: Vec<f64>, n: Vec<f64>, k: Vec<f64> },
    /// n² = Σ cᵢ λ^pᵢ (Schott and Zemax "Extended" formulas).
    Polynomial { terms: Vec<[f64; 2]> },
    /// n² = a + Σ Bᵢ λ²/(λ² − Cᵢ) + Σ cⱼ λ^pⱼ (crystal Sellmeier forms with IR terms).
    General { a: f64, poles: Vec<[f64; 2]>, terms: Vec<[f64; 2]> },
    /// Standard dry air (15 °C, 101 325 Pa, 0.03 % CO₂): Peck & Reeder, JOSA 62, 958 (1972).
    Air,
    Vacuum,
}

fn one() -> f64 {
    1.0
}

impl Dispersion {
    pub fn index(&self, wl_um: f64) -> C64 {
        match self {
            Dispersion::Constant { n, k } => c(*n, *k),
            Dispersion::Sellmeier { a, b, c: cs } => {
                let l2 = wl_um * wl_um;
                let n2: f64 = *a + b.iter().zip(cs).map(|(b, cc)| b * l2 / (l2 - cc)).sum::<f64>();
                c(n2.max(0.0).sqrt(), 0.0)
            }
            Dispersion::Cauchy { a, b, c: cc } => {
                let l2 = wl_um * wl_um;
                c(a + b / l2 + cc / (l2 * l2), 0.0)
            }
            Dispersion::DrudeLorentz { wp, f0, g0, osc } => {
                let w = ev_from_um(wl_um);
                let i = c(0.0, 1.0);
                let wc = c(w, 0.0);
                let mut eps = c(1.0, 0.0) - (f0 * wp * wp) / (wc * (wc + i * *g0));
                for o in osc {
                    let (f, g, wj) = (o[0], o[1], o[2]);
                    eps += (f * wp * wp) / (c(wj * wj - w * w, 0.0) - i * w * g);
                }
                let n = eps.sqrt();
                if n.im < 0.0 { -n } else { n }
            }
            Dispersion::Tabulated { wl, n, k } => c(interp(wl, n, wl_um), interp(wl, k, wl_um)),
            Dispersion::General { a, poles, terms } => {
                let l2 = wl_um * wl_um;
                let n2: f64 = a + poles.iter().map(|p| p[0] * l2 / (l2 - p[1])).sum::<f64>() + terms.iter().map(|t| t[0] * wl_um.powf(t[1])).sum::<f64>();
                c(n2.max(0.0).sqrt(), 0.0)
            }
            Dispersion::Polynomial { terms } => {
                let n2: f64 = terms.iter().map(|t| t[0] * wl_um.powf(t[1])).sum();
                c(n2.max(0.0).sqrt(), 0.0)
            }
            Dispersion::Air => {
                let s2 = 1.0 / (wl_um * wl_um);
                let nm1 = 1e-8 * (8060.51 + 2_480_990.0 / (132.274 - s2) + 17_455.7 / (39.329_57 - s2));
                c(1.0 + nm1, 0.0)
            }
            Dispersion::Vacuum => c(1.0, 0.0),
        }
    }
}

/// Bulk absorption beyond what is contained in k(λ).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Absorption {
    /// Internal (Fresnel-free) transmittance τᵢ(λ) for a reference thickness, as given in
    /// glass datasheets. Converted to α = −ln(τᵢ)/d.
    InternalTransmittance { thickness_mm: f64, wl_um: Vec<f64>, tau: Vec<f64> },
    /// Absorption coefficient α(λ) in 1/mm (intensity: I = I₀ e^{−αL}).
    Coefficient { wl_um: Vec<f64>, alpha_per_mm: Vec<f64> },
}

/// Thermal properties used by the beam-dump / heating model (SI units).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Thermal {
    /// kg/m³
    pub density: f64,
    /// J/(kg·K)
    pub heat_capacity: f64,
    /// W/(m·K)
    pub conductivity: f64,
    /// Total hemispherical emissivity of the surface (0..1).
    pub emissivity: f64,
    /// Melting / damage temperature in °C (informational warning threshold).
    #[serde(default)]
    pub max_temp_c: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Material {
    pub name: String,
    /// Ordinary index for uniaxial crystals; the only index for isotropic media.
    pub dispersion: Dispersion,
    /// Extraordinary index (present only for uniaxial birefringent crystals).
    #[serde(default)]
    pub extraordinary: Option<Dispersion>,
    #[serde(default)]
    pub absorption: Option<Absorption>,
    #[serde(default)]
    pub thermal: Option<Thermal>,
    /// Validity range of the dispersion data, µm.
    #[serde(default)]
    pub range_um: Option<[f64; 2]>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub category: String,
    /// The dispersion data give the index relative to air (as glass catalogues and Zemax do);
    /// the absolute index is n_rel · n_air(λ).
    #[serde(default)]
    pub relative_to_air: bool,
    /// Nonlinear (Kerr) index n₂ in m²/W (intensity form, n = n₀ + n₂ I).
    #[serde(default)]
    pub n2_m2_w: Option<f64>,
    /// Thermo-optic coefficient dn/dT (1/K), near 1 µm.
    #[serde(default)]
    pub dn_dt: Option<f64>,
    /// Second-order nonlinear susceptibility (crystals).
    #[serde(default)]
    pub chi2: Option<Chi2>,
    /// Published bulk (internal) laser-damage thresholds, one per measured wavelength.
    #[serde(default)]
    pub bulk_lidt: Vec<BulkLidt>,
}

/// Bulk laser-induced damage threshold as peak irradiance (the ns-regime criterion: Smith &
/// Do, Appl. Opt. 47, 4812 (2008) find intrinsic bulk breakdown at fixed irradiance, with no
/// fluence or induction-time dependence). Values quoted as fluence F are converted for a
/// Gaussian temporal pulse: I = F / (τ_FWHM·√(π/(4 ln 2))) = F / (1.0645 τ).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BulkLidt {
    pub intensity_w_cm2: f64,
    /// Pulse duration of the measurement (FWHM, s).
    pub pulse_s: f64,
    pub wl_nm: f64,
    /// Measured with a single-longitudinal-mode (seeded) laser.
    #[serde(default)]
    pub slm: bool,
    #[serde(default)]
    pub source: String,
}

/// χ⁽²⁾ tensor of a uniaxial crystal (contracted dᵢⱼ, pm/V).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "class")]
pub enum Chi2 {
    /// Point group 3m (BBO, LiNbO₃): d₂₂, d₃₁.
    #[serde(rename = "3m")]
    C3m { d22: f64, d31: f64 },
    /// Point group −42m (KDP, KD*P, ADP): d₃₆.
    #[serde(rename = "-42m")]
    C42m { d36: f64 },
}

impl Chi2 {
    /// Effective nonlinear coefficient (pm/V) for polar angle θ (k vs optic axis) and
    /// azimuth φ (crystal-physics convention, V. G. Dmitriev et al., "Handbook of Nonlinear
    /// Optical Crystals"). `type_one`: ooe interaction (negative crystal); otherwise eoe/oee.
    pub fn d_eff(&self, type_one: bool, theta: f64, phi: f64) -> f64 {
        match (self, type_one) {
            (Chi2::C3m { d22, d31 }, true) => d31 * theta.sin() - d22 * theta.cos() * (3.0 * phi).sin(),
            (Chi2::C3m { d22, .. }, false) => d22 * theta.cos().powi(2) * (3.0 * phi).cos(),
            (Chi2::C42m { d36 }, true) => -d36 * theta.sin() * (2.0 * phi).sin(),
            (Chi2::C42m { d36 }, false) => d36 * (2.0 * theta).sin() * (2.0 * phi).cos(),
        }
    }
}

impl Material {
    /// Absolute complex refractive index (used by all physics).
    pub fn index(&self, wl_um: f64) -> C64 {
        self.scale(wl_um) * self.dispersion.index(wl_um)
    }
    pub fn index_e(&self, wl_um: f64) -> Option<C64> {
        self.extraordinary.as_ref().map(|d| self.scale(wl_um) * d.index(wl_um))
    }
    /// Index as given by the data source (relative to air for catalogue glasses).
    pub fn index_catalog(&self, wl_um: f64) -> C64 {
        self.dispersion.index(wl_um)
    }
    fn scale(&self, wl_um: f64) -> f64 {
        if self.relative_to_air { Dispersion::Air.index(wl_um).re } else { 1.0 }
    }
    pub fn is_birefringent(&self) -> bool {
        self.extraordinary.is_some()
    }
    /// Intensity attenuation coefficient α in 1/mm: from k (α = 4πk/λ) plus any
    /// tabulated bulk absorption.
    pub fn alpha_per_mm(&self, wl_um: f64) -> f64 {
        let k = self.index(wl_um).im.max(0.0);
        let wl_mm = wl_um * 1e-3;
        let mut a = 4.0 * std::f64::consts::PI * k / wl_mm;
        match &self.absorption {
            Some(Absorption::InternalTransmittance { thickness_mm, wl_um: w, tau }) => {
                let t = interp(w, tau, wl_um).clamp(1e-300, 1.0);
                a += -t.ln() / thickness_mm;
            }
            Some(Absorption::Coefficient { wl_um: w, alpha_per_mm }) => {
                a += interp(w, alpha_per_mm, wl_um).max(0.0);
            }
            None => {}
        }
        a
    }
    /// True for metals / strongly absorbing media where a transmitted wave is fully
    /// absorbed within a fraction of a millimetre.
    pub fn is_opaque(&self, wl_um: f64) -> bool {
        self.alpha_per_mm(wl_um) > 1e3
    }
}

fn sellmeier(b: [f64; 3], c: [f64; 3]) -> Dispersion {
    Dispersion::Sellmeier { a: 1.0, b: b.to_vec(), c: c.to_vec() }
}
/// Sellmeier with resonance wavelengths λ₀ (µm) instead of C = λ₀².
fn sellmeier_l0(b: [f64; 3], l0: [f64; 3]) -> Dispersion {
    Dispersion::Sellmeier { a: 1.0, b: b.to_vec(), c: l0.iter().map(|l| l * l).collect() }
}

fn mat(name: &str, cat: &str, d: Dispersion, range: [f64; 2], source: &str) -> Material {
    Material {
        name: name.into(),
        dispersion: d,
        extraordinary: None,
        absorption: None,
        thermal: None,
        range_um: Some(range),
        source: source.into(),
        relative_to_air: !matches!(cat, "ambient"),
        n2_m2_w: None,
        dn_dt: None,
        chi2: None,
        bulk_lidt: vec![],
        category: cat.into(),
    }
}

fn thermal(density: f64, cp: f64, k: f64, eps: f64, tmax: f64) -> Option<Thermal> {
    Some(Thermal { density, heat_capacity: cp, conductivity: k, emissivity: eps, max_temp_c: Some(tmax) })
}

/// Built-in material catalogue.
pub fn catalog() -> Vec<Material> {
    let schott = "SCHOTT optical glass datasheet Sellmeier coefficients";
    let mut v = vec![
        Material {
            name: "Vacuum".into(),
            dispersion: Dispersion::Vacuum,
            extraordinary: None,
            absorption: None,
            thermal: None,
            range_um: None,
            source: "exact".into(),
            category: "ambient".into(),
            relative_to_air: false,
            n2_m2_w: None,
            dn_dt: None,
            chi2: None,
            bulk_lidt: vec![],
        },
        mat("Air", "ambient", Dispersion::Air, [0.23, 1.69], "Peck & Reeder, JOSA 62, 958 (1972); dry air 15 °C, 101.325 kPa"),
        mat(
            "Water",
            "liquid",
            Dispersion::Sellmeier {
                a: 1.0,
                b: vec![5.684027565e-1, 1.726177391e-1, 2.086189578e-2, 1.130748688e-1],
                c: vec![5.101829712e-3, 1.821153936e-2, 2.620722293e-2, 1.069792721e1],
            },
            [0.182, 1.129],
            "Daimon & Masumura, Appl. Opt. 46, 3811 (2007), 20 °C",
        ),
        mat("N-BK7", "glass", sellmeier([1.03961212, 0.231792344, 1.01046945], [0.00600069867, 0.0200179144, 103.560653]), [0.3, 2.5], schott),
        mat("N-SF11", "glass", sellmeier([1.73759695, 0.313747346, 1.89878101], [0.013188707, 0.0623068142, 155.23629]), [0.37, 2.5], schott),
        mat("N-SF10", "glass", sellmeier([1.62153902, 0.256287842, 1.64447552], [0.0122241457, 0.0595736775, 147.468793]), [0.38, 2.5], schott),
        mat("N-SF6", "glass", sellmeier([1.77931763, 0.338149866, 2.08734474], [0.0133714182, 0.0617533621, 174.01759]), [0.37, 2.5], schott),
        mat("N-SF5", "glass", sellmeier([1.52481889, 0.187085527, 1.42729015], [0.011254756, 0.0588995392, 129.141675]), [0.37, 2.5], schott),
        mat("N-F2", "glass", sellmeier([1.39757037, 0.159201403, 1.2686543], [0.00995906143, 0.0546931752, 119.248346]), [0.32, 2.5], schott),
        mat("N-SF6HT", "glass", sellmeier([1.77931763, 0.338149866, 2.08734474], [0.0133714182, 0.0617533621, 174.01759]), [0.37, 2.5], schott),
        mat("N-LAK22", "glass", sellmeier([1.14229781, 0.535138441, 1.04088385], [0.00585778594, 0.0198546147, 100.834017]), [0.31, 2.5], schott),
        mat("N-SF57", "glass", sellmeier([1.87543831, 0.37375749, 2.30001797], [0.0141749518, 0.0640509927, 177.389795]), [0.4, 2.5], schott),
        mat("N-BAK4", "glass", sellmeier([1.28834642, 0.132817724, 0.945395373], [0.00779980626, 0.0315631177, 105.965875]), [0.31, 2.5], schott),
        mat("N-SF2", "glass", sellmeier([1.47343127, 0.163681849, 1.36920899], [0.0109019098, 0.0585683687, 127.404933]), [0.35, 2.5], schott),
        mat("N-LASF9", "glass", sellmeier([2.00029547, 0.298926886, 1.80691843], [0.0121426017, 0.0538736236, 156.530829]), [0.37, 2.5], schott),
        mat("N-SK2", "glass", sellmeier([1.28189012, 0.257738258, 0.96818604], [0.0072719164, 0.0242823527, 110.377773]), [0.31, 2.5], schott),
        mat("N-BAF10", "glass", sellmeier([1.5851495, 0.143559385, 1.08521269], [0.00926681282, 0.0424489805, 105.613573]), [0.35, 2.5], schott),
        mat(
            "Fused Silica",
            "glass",
            sellmeier_l0([0.6961663, 0.4079426, 0.8974794], [0.0684043, 0.1162414, 9.896161]),
            [0.21, 6.7],
            "Malitson, JOSA 55, 1205 (1965), 20 °C",
        ),
        mat(
            "CaF2",
            "crystal",
            sellmeier_l0([0.5675888, 0.4710914, 3.8484723], [0.050263605, 0.1003909, 34.649040]),
            [0.23, 9.7],
            "Malitson, Appl. Opt. 2, 1103 (1963), 24 °C",
        ),
        mat(
            "ZnSe",
            "crystal",
            sellmeier_l0([4.45813734, 0.467216334, 2.89566290], [0.200859853, 0.391371166, 47.1362108]),
            [0.54, 18.2],
            "Connolly et al., Proc. SPIE 0181 (1979)",
        ),
        // Thin-film materials: deposited-film indices depend on process; these are representative Cauchy fits.
        mat("SiO2 (film)", "film", sellmeier_l0([0.6961663, 0.4079426, 0.8974794], [0.0684043, 0.1162414, 9.896161]), [0.21, 3.0], "bulk fused silica (Malitson) used for evaporated SiO₂ film"),
        mat("Ta2O5 (film)", "film", Dispersion::Cauchy { a: 2.05, b: 0.016, c: 0.0 }, [0.35, 2.0], "representative IBS Ta₂O₅ film, approximate Cauchy fit"),
        mat("TiO2 (film)", "film", Dispersion::Cauchy { a: 2.2, b: 0.04, c: 0.0 }, [0.42, 2.0], "representative e-beam TiO₂ film, approximate Cauchy fit"),
        mat("HfO2 (film)", "film", Dispersion::Cauchy { a: 1.93, b: 0.012, c: 0.0 }, [0.25, 2.0], "representative HfO₂ film, approximate Cauchy fit"),
        mat("MgF2 (film)", "film", Dispersion::Cauchy { a: 1.37, b: 0.003, c: 0.0 }, [0.2, 5.0], "representative MgF₂ film, approximate Cauchy fit"),
    ];

    // N-BK7 thermo-mechanical data: Thorlabs N-BK7 specification table (density, heat capacity,
    // softening point) and SCHOTT datasheet (thermal conductivity 1.114 W/mK).
    if let Some(bk7) = v.iter_mut().find(|m| m.name == "N-BK7") {
        bk7.thermal = Some(Thermal { density: 2510.0, heat_capacity: 858.0, conductivity: 1.114, emissivity: 0.9, max_temp_c: Some(550.0) });
        // dn/dT 2.4e-6/K (+20/+40 °C, 1060 nm; Thorlabs N-BK7 table); n₂ ≈ 3.4e-20 m²/W
        // (Adair, Chase & Payne, Phys. Rev. B 39, 3337 (1989), ±15 %)
        bk7.dn_dt = Some(2.4e-6);
        bk7.n2_m2_w = Some(3.4e-20);
    }
    // Handbook thermo-optic / Kerr data (≈1 µm, room temperature; typical ±10–20 %):
    // fused silica: Corning 7980 datasheet (K, ρ, c_p), dn/dT ≈ 1.0e-5/K; n₂ = 2.74e-20 m²/W
    // (Milam, Appl. Opt. 37, 546 (1998)). CaF₂: n₂ ≈ 1.9e-20, dn/dT ≈ −1.06e-5. Sapphire:
    // n₂ ≈ 3.0e-20, dn/dT ≈ 1.3e-5, K ≈ 33 W/mK (mean of a/c axes).
    let set = |v: &mut Vec<Material>, name: &str, th: Thermal, dndt: f64, n2: f64| {
        if let Some(m) = v.iter_mut().find(|m| m.name == name) {
            m.thermal = Some(th);
            m.dn_dt = Some(dndt);
            m.n2_m2_w = Some(n2);
        }
    };
    set(&mut v, "Fused Silica", Thermal { density: 2201.0, heat_capacity: 770.0, conductivity: 1.38, emissivity: 0.9, max_temp_c: Some(1585.0) }, 1.0e-5, 2.74e-20);
    set(&mut v, "CaF2", Thermal { density: 3180.0, heat_capacity: 854.0, conductivity: 9.71, emissivity: 0.9, max_temp_c: Some(1418.0) }, -1.06e-5, 1.9e-20);
    set(&mut v, "Sapphire", Thermal { density: 3980.0, heat_capacity: 750.0, conductivity: 33.0, emissivity: 0.9, max_temp_c: Some(2040.0) }, 1.3e-5, 3.0e-20);

    // Nonlinear crystals (uniaxial). Dispersion validated against the standard phase-matching
    // angles (BBO type I 1064→532: 22.8°, 532→266: 47.6°; KDP type I 1064: 41.2°).
    let sell = |a: f64, b: f64, cc: f64, extra: Vec<[f64; 2]>, terms: Vec<[f64; 2]>| {
        // a + b/(λ²−c) = (a − b/c) + (b/c) λ²/(λ²−c)
        let mut poles = vec![[b / cc, cc]];
        poles.extend(extra);
        Dispersion::General { a: a - b / cc, poles, terms }
    };
    if let Some(air) = v.iter_mut().find(|m| m.name == "Air") {
        // n₂(air) ≈ 3e-23 m²/W (≈800 nm; Couairon & Mysyrowicz, Phys. Rep. 441, 47 (2007))
        air.n2_m2_w = Some(3.0e-23);
    }
    let mut nl = |name: &str, o: Dispersion, e: Dispersion, range: [f64; 2], chi2: Chi2, src: &str| {
        v.push(Material {
            name: name.into(),
            dispersion: o,
            extraordinary: Some(e),
            absorption: None,
            thermal: None,
            range_um: Some(range),
            source: src.into(),
            category: "nonlinear".into(),
            relative_to_air: true,
            n2_m2_w: None,
            dn_dt: None,
            chi2: Some(chi2),
            bulk_lidt: vec![],
        });
    };
    nl(
        "BBO",
        sell(2.7359, 0.01878, 0.01822, vec![], vec![[-0.01354, 2.0]]),
        sell(2.3753, 0.01224, 0.01667, vec![], vec![[-0.01516, 2.0]]),
        [0.205, 2.6],
        Chi2::C3m { d22: 2.2, d31: 0.04 },
        "β-BaB₂O₄: Kato, IEEE J. Quantum Electron. 22, 1013 (1986); d₂₂ = 2.2 pm/V, d₃₁ = 0.04 pm/V (Eckardt et al. 1990, SNLO)",
    );
    nl(
        "KDP",
        sell(2.259276, 0.01008956, 0.012942625, vec![[13.00522, 400.0]], vec![]),
        sell(2.132668, 0.008637494, 0.012281043, vec![[3.2279924, 400.0]], vec![]),
        [0.2134, 1.529],
        Chi2::C42m { d36: 0.39 },
        "KH₂PO₄: Zernike, J. Opt. Soc. Am. 54, 1215 (1964); d₃₆ = 0.39 pm/V (Eckardt et al., IEEE JQE 26, 922 (1990))",
    );

    if let Some(b) = v.iter_mut().find(|m| m.name == "BBO") {
        // n₂ = (11 ± 2)·10⁻¹⁴ esu at 1064 nm (DeSalvo et al., IEEE JQE 32, 1324 (1996), Table I)
        // → 4π·10⁷/(n₀c)·n₂[esu] = 2.8·10⁻¹⁶ cm²/W
        b.n2_m2_w = Some(2.8e-20);
    }

    // Metals: measured optical constants (tabulated), plus Lorentz–Drude fits for the IR.
    use crate::metal_data::*;
    let tab = |rows: &[[f64; 3]]| Dispersion::Tabulated {
        wl: rows.iter().map(|r| r[0]).collect(),
        n: rows.iter().map(|r| r[1]).collect(),
        k: rows.iter().map(|r| r[2]).collect(),
    };
    let jc = "Johnson & Christy, Phys. Rev. B 6, 4370 (1972), via refractiveindex.info (CC0)";
    let measured: [(&str, Dispersion, [f64; 2], &str, Option<Thermal>); 5] = [
        ("Silver", tab(&AG_JC), [0.188, 1.94], jc, thermal(10490.0, 235.0, 429.0, 0.03, 961.8)),
        ("Gold", tab(&AU_JC), [0.188, 1.94], jc, thermal(19300.0, 129.0, 318.0, 0.02, 1064.0)),
        ("Copper", tab(&CU_JC), [0.188, 1.94], jc, thermal(8960.0, 385.0, 401.0, 0.04, 1084.6)),
        ("Chromium", tab(&CR_JC), [0.188, 1.94], "Johnson & Christy, Phys. Rev. B 9, 5056 (1974), via refractiveindex.info (CC0)", thermal(7190.0, 449.0, 93.9, 0.08, 1907.0)),
        ("Aluminium", tab(&AL_RAKIC), [0.15, 25.0], "Rakić, Appl. Opt. 34, 4755 (1995), via refractiveindex.info (CC0)", thermal(2700.0, 897.0, 237.0, 0.05, 660.3)),
    ];
    for (name, d, range, src, th) in measured {
        v.push(Material { name: name.into(), dispersion: d, extraordinary: None, absorption: None, thermal: th, range_um: Some(range), source: src.into(), category: "metal".into(), relative_to_air: false, n2_m2_w: None, dn_dt: None, chi2: None, bulk_lidt: vec![] });
    }
    let rakic = "Rakić et al., Appl. Opt. 37, 5271 (1998), Lorentz–Drude fit (few-% accuracy; use for IR beyond tabulated data)";
    let metals: [(&str, f64, f64, f64, Vec<[f64; 3]>); 3] = [
        (
            "Silver (Lorentz–Drude)",
            9.01, 0.845, 0.048,
            vec![[0.065, 3.886, 0.816], [0.124, 0.452, 4.481], [0.011, 0.065, 8.185], [0.840, 0.916, 9.083], [5.646, 2.419, 20.29]],
        ),
        (
            "Gold (Lorentz–Drude)",
            9.03, 0.760, 0.053,
            vec![[0.024, 0.241, 0.415], [0.010, 0.345, 0.830], [0.071, 0.870, 2.969], [0.601, 2.494, 4.304], [4.384, 2.214, 13.32]],
        ),
        (
            "Copper (Lorentz–Drude)",
            10.83, 0.575, 0.030,
            vec![[0.061, 0.378, 0.291], [0.104, 1.056, 2.957], [0.723, 3.213, 5.300], [0.638, 4.305, 11.18]],
        ),
    ];
    for (name, wp, f0, g0, osc) in metals {
        v.push(Material {
            name: name.into(),
            dispersion: Dispersion::DrudeLorentz { wp, f0, g0, osc },
            extraordinary: None,
            absorption: None,
            thermal: None,
            range_um: Some([0.25, 12.0]),
            source: rakic.into(),
            category: "metal".into(),
            relative_to_air: false,
            n2_m2_w: None,
            dn_dt: None,
            chi2: None,
            bulk_lidt: vec![],
        });
    }

    // Uniaxial crystals.
    let mut uni = |name: &str, o: Dispersion, e: Dispersion, range: [f64; 2], src: &str| {
        v.push(Material {
            name: name.into(),
            dispersion: o,
            extraordinary: Some(e),
            absorption: None,
            thermal: None,
            range_um: Some(range),
            source: src.into(),
            category: "birefringent".into(),
            relative_to_air: true,
            n2_m2_w: None,
            dn_dt: None,
            chi2: None,
            bulk_lidt: vec![],
        });
    };
    uni(
        "Crystal Quartz",
        Dispersion::Sellmeier { a: 1.28604141, b: vec![1.07044083, 1.10202242], c: vec![1.00585997e-2, 100.0] },
        Dispersion::Sellmeier { a: 1.28851804, b: vec![1.09509924, 1.15662475], c: vec![1.02101864e-2, 100.0] },
        [0.198, 2.05],
        "Ghosh, Opt. Commun. 163, 95 (1999), 20 °C",
    );
    uni(
        "Calcite",
        Dispersion::Sellmeier { a: 1.73358749, b: vec![0.96464345, 1.82831454], c: vec![1.94325203e-2, 120.0] },
        Dispersion::Sellmeier { a: 1.35859695, b: vec![0.82427830, 0.14429128], c: vec![1.06689543e-2, 120.0] },
        [0.204, 2.172],
        "Ghosh, Opt. Commun. 163, 95 (1999), 20 °C",
    );
    uni(
        "Sapphire",
        sellmeier_l0([1.4313493, 0.65054713, 5.3414021], [0.0726631, 0.1193242, 18.028251]),
        sellmeier_l0([1.5039759, 0.55069141, 6.5927379], [0.0740288, 0.1216529, 20.072248]),
        [0.2, 5.0],
        "Malitson & Dodge, JOSA 62, 1405 (1972), 20 °C",
    );
    uni(
        "MgF2",
        sellmeier_l0([0.48755108, 0.39875031, 2.3120353], [0.04338408, 0.09461442, 23.793604]),
        sellmeier_l0([0.41344023, 0.50497499, 2.4904862], [0.03684262, 0.09076162, 23.771995]),
        [0.2, 7.0],
        "Dodge, Appl. Opt. 23, 1980 (1984)",
    );

    // Bulk laser-damage thresholds (peak irradiance; see `BulkLidt`). Intrinsic,
    // self-focusing-corrected values where they exist; others as published. Unset where no
    // published value was found (CaF₂ at ns, N-SF11 and other dense flints, calcite).
    let fl = |f_j_cm2: f64, tau: f64| f_j_cm2 / (1.0645 * tau);
    let bulk = |v: &mut Vec<Material>, name: &str, l: Vec<BulkLidt>| {
        if let Some(m) = v.iter_mut().find(|m| m.name == name) {
            m.bulk_lidt = l;
        }
    };
    let b = |i: f64, tau: f64, wl: f64, slm: bool, src: &str| BulkLidt { intensity_w_cm2: i, pulse_s: tau, wl_nm: wl, slm, source: src.into() };
    bulk(&mut v, "Fused Silica", vec![b(4.75e11, 8e-9, 1064.0, true, "Smith & Do, Appl. Opt. 47, 4812 (2008): 4.75 ± 0.25 kW/µm², 1-on-1, SLM, self-focusing corrected")]);
    bulk(&mut v, "N-BK7", vec![b(fl(4125.0, 8e-9), 8e-9, 1064.0, true, "Kimmel, Do & Smith, Proc. SPIE 8190, 81900Z (2011): 4125 J/cm² 1-on-1, SLM, self-focusing corrected")]);
    bulk(&mut v, "Crystal Quartz", vec![
        b(1.32e11, 21e-9, 1064.0, false, "Merkle, Bass & Swimm, NBS Spec. Publ. 669, 50 (1984): 132 GW/cm², 1-on-1 (not self-focusing corrected)"),
        b(1.02e11, 15e-9, 532.0, false, "Merkle, Bass & Swimm, NBS Spec. Publ. 669, 50 (1984): 102 GW/cm², 1-on-1 (not self-focusing corrected)"),
    ]);
    bulk(&mut v, "Sapphire", vec![b(fl(129.0, 5e-9), 5e-9, 532.0, false, "Bussière et al., Appl. Opt. 51, 7826 (2012): 129 J/cm², 1-on-1")]);
    bulk(&mut v, "BBO", vec![
        b(4.5e9, 9e-9, 1064.0, false, "Kouta, Appl. Opt. 38, 545 (1999): 4.5 GW/cm², 8–10 ns, 10 Hz S-on-1"),
        b(2.3e9, 9e-9, 532.0, false, "Kouta, Appl. Opt. 38, 545 (1999): 2.3 GW/cm², 8–10 ns, 10 Hz S-on-1"),
        b(0.9e9, 9e-9, 355.0, false, "Kouta, Appl. Opt. 38, 545 (1999): 0.9 GW/cm², 8–10 ns, 10 Hz S-on-1"),
        b(0.3e9, 9e-9, 266.0, false, "Kouta, Appl. Opt. 38, 545 (1999): 0.3 GW/cm², 8–10 ns, 10 Hz S-on-1"),
    ]);
    bulk(&mut v, "KDP", vec![
        b(fl(20.0, 3e-9), 3e-9, 1064.0, false, "Rainer, Atherton & De Yoreo, Proc. SPIE 1848, 46 (1993): production KDP survives > 20 J/cm² (lower bound, defect-limited)"),
        b(fl(15.0, 3e-9), 3e-9, 355.0, false, "Rainer, Atherton & De Yoreo, Proc. SPIE 1848, 46 (1993): production KDP survives > 15 J/cm² (lower bound, defect-limited)"),
    ]);
    v
}

pub fn find(name: &str) -> Option<Material> {
    catalog().into_iter().find(|m| m.name.eq_ignore_ascii_case(name))
}

/// Thermal materials for beam dumps (room-temperature handbook values).
pub fn thermal_catalog() -> Vec<(String, Thermal, String)> {
    let h = "room-temperature handbook values (CRC Handbook / ASM)";
    vec![
        ("Aluminium 6061, black anodised".into(), Thermal { density: 2700.0, heat_capacity: 896.0, conductivity: 167.0, emissivity: 0.85, max_temp_c: Some(582.0) }, h.into()),
        ("Copper (oxidised)".into(), Thermal { density: 8960.0, heat_capacity: 385.0, conductivity: 401.0, emissivity: 0.6, max_temp_c: Some(1084.6) }, h.into()),
        ("Stainless steel 304".into(), Thermal { density: 8000.0, heat_capacity: 500.0, conductivity: 16.2, emissivity: 0.35, max_temp_c: Some(1400.0) }, h.into()),
        ("Graphite".into(), Thermal { density: 1800.0, heat_capacity: 710.0, conductivity: 120.0, emissivity: 0.9, max_temp_c: Some(3000.0) }, h.into()),
        ("Silicon carbide".into(), Thermal { density: 3210.0, heat_capacity: 750.0, conductivity: 120.0, emissivity: 0.9, max_temp_c: Some(1600.0) }, h.into()),
        ("Tungsten".into(), Thermal { density: 19250.0, heat_capacity: 132.0, conductivity: 173.0, emissivity: 0.3, max_temp_c: Some(3422.0) }, h.into()),
    ]
}
