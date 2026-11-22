//! Emission spectra (spectral power density vs vacuum wavelength) and their sampling.
//! Scene-facing units are nanometres; `sample_um` returns micrometres.

use crate::math::{Cdf1D, Rng};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Line {
    pub wl_nm: f64,
    /// Relative power of the line.
    pub weight: f64,
    /// Gaussian FWHM of the line (0 = monochromatic).
    #[serde(default)]
    pub fwhm_nm: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Spectrum {
    Monochromatic { wl_nm: f64 },
    /// Gaussian line shape (inhomogeneous broadening, e.g. multimode lasers, LEDs approx.).
    Gaussian { center_nm: f64, fwhm_nm: f64 },
    /// Lorentzian line shape (homogeneous broadening, e.g. single-frequency lasers).
    /// FWHM is specified in wavelength; truncated at ±50 FWHM.
    Lorentzian { center_nm: f64, fwhm_nm: f64 },
    /// Planck blackbody (spectral exitance per unit wavelength) restricted to a band.
    Blackbody { temp_k: f64, min_nm: f64, max_nm: f64 },
    /// Discrete emission lines (e.g. gas-discharge lamps).
    Lines { lines: Vec<Line> },
    /// Tabulated relative spectral power density per nm, linearly interpolated.
    Tabulated { wl_nm: Vec<f64>, power: Vec<f64> },
}

/// Planck's law per unit wavelength (arbitrary scale), λ in µm.
pub fn planck(wl_um: f64, temp_k: f64) -> f64 {
    const C2: f64 = 14_387.768_8; // hc/k_B in µm·K (CODATA 2018)
    let x = C2 / (wl_um * temp_k);
    if x > 700.0 {
        return 0.0;
    }
    1.0 / (wl_um.powi(5) * x.exp_m1())
}

/// Prepared spectrum with a fast inverse-CDF sampler.
#[derive(Clone, Debug)]
pub enum SpectrumSampler {
    Mono(f64),
    Table(Cdf1D),
    Lines { cdf: Vec<f64>, lines: Vec<(f64, f64)> }, // (center µm, sigma µm)
}

impl Spectrum {
    pub fn sampler(&self) -> SpectrumSampler {
        match self {
            Spectrum::Monochromatic { wl_nm } => SpectrumSampler::Mono(wl_nm * 1e-3),
            Spectrum::Gaussian { center_nm, fwhm_nm } | Spectrum::Lorentzian { center_nm, fwhm_nm }
                if *fwhm_nm <= 0.0 =>
            {
                SpectrumSampler::Mono(center_nm * 1e-3)
            }
            Spectrum::Gaussian { center_nm, fwhm_nm } => {
                let s = fwhm_nm / (2.0 * (2.0 * 2f64.ln()).sqrt());
                SpectrumSampler::Lines { cdf: vec![1.0], lines: vec![(center_nm * 1e-3, s * 1e-3)] }
            }
            Spectrum::Lines { lines } => {
                let total: f64 = lines.iter().map(|l| l.weight.max(0.0)).sum();
                let mut acc = 0.0;
                let mut cdf = vec![];
                let mut ls = vec![];
                for l in lines {
                    acc += l.weight.max(0.0) / total.max(1e-300);
                    cdf.push(acc);
                    let s = l.fwhm_nm / (2.0 * (2.0 * 2f64.ln()).sqrt());
                    ls.push((l.wl_nm * 1e-3, s * 1e-3));
                }
                SpectrumSampler::Lines { cdf, lines: ls }
            }
            _ => {
                let (x, p) = self.tabulate(4001);
                SpectrumSampler::Table(Cdf1D::new(x.iter().map(|v| v * 1e-3).collect(), p))
            }
        }
    }

    /// Tabulate the relative spectral density on a wavelength grid (nm).
    pub fn tabulate(&self, n: usize) -> (Vec<f64>, Vec<f64>) {
        let (lo, hi) = self.range_nm();
        let xs: Vec<f64> = (0..n).map(|i| lo + (hi - lo) * i as f64 / (n - 1) as f64).collect();
        let ps = xs.iter().map(|&x| self.density(x)).collect();
        (xs, ps)
    }

    pub fn range_nm(&self) -> (f64, f64) {
        match self {
            Spectrum::Monochromatic { wl_nm } => (wl_nm - 1e-6, wl_nm + 1e-6),
            Spectrum::Gaussian { center_nm, fwhm_nm } => {
                let w = fwhm_nm.max(1e-9) * 2.5;
                (center_nm - w, center_nm + w)
            }
            Spectrum::Lorentzian { center_nm, fwhm_nm } => {
                let w = fwhm_nm.max(1e-9) * 50.0;
                (center_nm - w, center_nm + w)
            }
            Spectrum::Blackbody { min_nm, max_nm, .. } => (*min_nm, *max_nm),
            Spectrum::Lines { lines } => {
                let lo = lines.iter().map(|l| l.wl_nm - 3.0 * l.fwhm_nm).fold(f64::MAX, f64::min);
                let hi = lines.iter().map(|l| l.wl_nm + 3.0 * l.fwhm_nm).fold(f64::MIN, f64::max);
                (lo - 1.0, hi + 1.0)
            }
            Spectrum::Tabulated { wl_nm, .. } => (wl_nm[0], *wl_nm.last().unwrap()),
        }
    }

    /// Relative spectral power density at λ (nm). Lines are rendered as narrow Gaussians.
    pub fn density(&self, x: f64) -> f64 {
        let g = |c: f64, fwhm: f64| {
            let s = (fwhm / (2.0 * (2.0 * 2f64.ln()).sqrt())).max(1e-9);
            (-(x - c).powi(2) / (2.0 * s * s)).exp() / s
        };
        match self {
            Spectrum::Monochromatic { wl_nm } => g(*wl_nm, 1e-6),
            Spectrum::Gaussian { center_nm, fwhm_nm } => g(*center_nm, *fwhm_nm),
            Spectrum::Lorentzian { center_nm, fwhm_nm } => {
                let h = 0.5 * fwhm_nm.max(1e-12);
                h / ((x - center_nm).powi(2) + h * h)
            }
            Spectrum::Blackbody { temp_k, min_nm, max_nm } => {
                if x < *min_nm || x > *max_nm { 0.0 } else { planck(x * 1e-3, *temp_k) }
            }
            Spectrum::Lines { lines } => lines.iter().map(|l| l.weight * g(l.wl_nm, l.fwhm_nm.max(0.05))).sum(),
            Spectrum::Tabulated { wl_nm, power } => {
                if x < wl_nm[0] || x > *wl_nm.last().unwrap() { 0.0 } else { crate::math::interp(wl_nm, power, x).max(0.0) }
            }
        }
    }

    /// Representative (power-weighted mean) wavelength in nm.
    pub fn mean_nm(&self) -> f64 {
        match self {
            Spectrum::Monochromatic { wl_nm } => *wl_nm,
            Spectrum::Gaussian { center_nm, .. } | Spectrum::Lorentzian { center_nm, .. } => *center_nm,
            _ => {
                let (x, p) = self.tabulate(4001);
                let s: f64 = p.iter().sum();
                x.iter().zip(&p).map(|(a, b)| a * b).sum::<f64>() / s.max(1e-300)
            }
        }
    }

    /// Coherence length in mm using Mandel's definition
    /// L_c = c·∫|γ(τ)|²dτ = ∫S(σ)²dσ / (∫S(σ)dσ)², σ = 1/λ (wavenumber).
    /// Gaussian: L_c = √(2 ln2/π)·λ²/Δλ ≈ 0.664 λ²/Δλ; Lorentzian: λ²/(πΔλ).
    /// Returns None for (strictly) monochromatic light.
    pub fn coherence_length_mm(&self) -> Option<f64> {
        let nm_to_mm = 1e-6;
        match self {
            Spectrum::Monochromatic { .. } => None,
            Spectrum::Gaussian { center_nm, fwhm_nm } => {
                if *fwhm_nm <= 0.0 { None } else { Some((2.0 * 2f64.ln() / std::f64::consts::PI).sqrt() * center_nm * center_nm / fwhm_nm * nm_to_mm) }
            }
            Spectrum::Lorentzian { center_nm, fwhm_nm } => {
                if *fwhm_nm <= 0.0 { None } else { Some(center_nm * center_nm / (std::f64::consts::PI * fwhm_nm) * nm_to_mm) }
            }
            _ => {
                let (x, p) = self.tabulate(20001);
                // change variables to wavenumber σ = 1/λ: S_σ = S_λ λ², dσ = dλ/λ²
                let mut num = 0.0;
                let mut den = 0.0;
                for i in 1..x.len() {
                    let dl = x[i] - x[i - 1];
                    let l = 0.5 * (x[i] + x[i - 1]) * nm_to_mm;
                    let s_l = 0.5 * (p[i] + p[i - 1]);
                    let s_sigma = s_l * l * l;
                    let dsigma = dl * nm_to_mm / (l * l);
                    num += s_sigma * s_sigma * dsigma;
                    den += s_sigma * dsigma;
                }
                if den > 0.0 { Some(num / (den * den)) } else { None }
            }
        }
    }
}

impl SpectrumSampler {
    pub fn sample_um(&self, rng: &mut Rng) -> f64 {
        match self {
            SpectrumSampler::Mono(w) => *w,
            SpectrumSampler::Table(c) => c.sample(rng.uniform()),
            SpectrumSampler::Lines { cdf, lines } => {
                let u = rng.uniform();
                let i = cdf.partition_point(|&c| c < u).min(lines.len() - 1);
                let (c, s) = lines[i];
                if s > 0.0 { (c + s * rng.normal()).max(1e-3) } else { c }
            }
        }
    }
}
