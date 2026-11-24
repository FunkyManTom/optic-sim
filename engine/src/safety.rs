//! High-power safety checks along each laser's dominant beam path.
//!
//! * Laser-induced damage: peak fluence (pulsed) and linear power density (CW, Thorlabs
//!   convention: power / 1/e² beam diameter) on every surface, compared with the element's
//!   datasheet LIDT scaled to the actual pulse length (∝ √τ) and wavelength (∝ λ) — the usual
//!   scaling for the ~10 ps–1 µs (thermal / defect-driven) regime.
//! * B-integral: B = (2π/λ) ∫ n₂ I ds through every medium on the path (peak intensity of the
//!   pulse, second-moment beam size), plus the critical power for whole-beam self-focusing
//!   P_cr = 3.77 λ² / (8π n₀ n₂) in each material.
//! * Thermal lensing: absorbed power P in an optic of conductivity K with thermo-optic
//!   coefficient dn/dT heated by a Gaussian beam of radius w forms a lens
//!   f_th = π K w² / (P · dn/dT) (Innocenzi, Yura, Fincher & Fields, Appl. Phys. Lett. 56,
//!   1831 (1990); thermal expansion / stress-optic terms neglected). The wavefront error at the
//!   beam radius, w²/(2 f_th) = P·dn/dT/(2πK), is reported in waves.

use crate::build::World;
use crate::gaussian::Caustic;
use crate::scene::{ElementKind, Scene};
use crate::trace::Acc;
use serde::Serialize;
use std::f64::consts::PI;

#[derive(Clone, Debug, Serialize)]
pub struct DamageCheck {
    pub source_id: String,
    pub element_id: String,
    pub surface: String,
    /// "pulsed fluence" or "CW linear power density"
    pub kind: String,
    pub value: f64,
    pub threshold: f64,
    pub unit: String,
    pub ratio: f64,
    /// "ok" | "caution" (≥ 50 % of threshold) | "damage likely" (≥ 100 %)
    pub level: String,
    pub note: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct BIntegral {
    pub source_id: String,
    pub peak_power_w: f64,
    pub total_rad: f64,
    /// (element id or "air", B in rad)
    pub contributions: Vec<(String, f64)>,
    /// (medium, critical power W) for media where the peak power exceeds it
    pub self_focusing: Vec<(String, f64)>,
    pub level: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ThermalLens {
    pub element_id: String,
    pub heat_w: f64,
    pub beam_radius_mm: f64,
    pub focal_length_mm: f64,
    pub opd_waves: f64,
    pub level: String,
    pub note: String,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct SafetyReport {
    pub damage: Vec<DamageCheck>,
    pub b_integral: Vec<BIntegral>,
    pub thermal_lens: Vec<ThermalLens>,
    /// Ghost foci and bulk-damage checks on all significant beam paths.
    pub ghosts: crate::ghost::GhostReport,
    pub warnings: Vec<String>,
}

pub fn level(ratio: f64) -> String {
    if ratio >= 1.0 {
        "damage likely".into()
    } else if ratio >= 0.5 {
        "caution".into()
    } else {
        "ok".into()
    }
}

/// Surface LIDT checks along one caustic, for its surfaces from index `from` on.
pub fn surface_damage(scene: &Scene, world: &World, c: &Caustic, from: usize) -> Vec<DamageCheck> {
    let mut out = vec![];
    let el_spec = |id: &str| scene.elements.iter().find(|e| e.id == id);
    let Some(src) = world.sources.iter().find(|s| s.id == c.source_id) else { return out };
    let lam_nm = c.wavelength_nm;
    let p_avg = src.power;
    for sb in c.surfaces.iter().skip(from) {
        let Some(e) = el_spec(&sb.element_id) else { continue };
        let Some(l) = &e.lidt else { continue };
        let (w1, w2) = (sb.wx.max(1e-6), sb.wy.max(1e-6));
        if let (Some(pl), Some(tau)) = (&l.pulsed, src.emission.duration()) {
            let rep_rate = match &src.emission {
                crate::scene::Emission::Pulsed { rep_rate_hz, .. } => *rep_rate_hz,
                _ => 1.0,
            };
            let energy = p_avg / rep_rate.max(1e-30);
            // Gaussian peak fluence 2E/(π w₁ w₂); mm² → cm²
            let f = 2.0 * energy * sb.power_in / (PI * w1 * w2) * 100.0;
            let thr = pl.fluence_j_cm2 * (tau / pl.pulse_s).sqrt() * (lam_nm / pl.wl_nm);
            let ratio = f / thr;
            let mut note = String::new();
            let tr = tau / pl.pulse_s;
            if !(0.01..=100.0).contains(&tr) || tau < 1e-11 {
                note = "pulse length far from the datasheet reference — √τ scaling is unreliable (ultrashort pulses damage by ionisation)".into();
            }
            out.push(DamageCheck { source_id: c.source_id.clone(), element_id: sb.element_id.clone(), surface: sb.surface.clone(), kind: "pulsed fluence".into(), value: f, threshold: thr, unit: "J/cm²".into(), ratio, level: level(ratio), note });
        }
        if let Some(cw) = &l.cw {
            // linear power density: P / (1/e² diameter), mm → cm
            let lpd = p_avg * sb.power_in / (2.0 * (w1 * w2).sqrt()) * 10.0;
            let thr = cw.w_per_cm * (lam_nm / cw.wl_nm);
            let ratio = lpd / thr;
            out.push(DamageCheck { source_id: c.source_id.clone(), element_id: sb.element_id.clone(), surface: sb.surface.clone(), kind: "CW linear power density".into(), value: lpd, threshold: thr, unit: "W/cm".into(), ratio, level: level(ratio), note: String::new() });
        }
    }
    out
}

pub fn check(scene: &Scene, world: &World, acc: &Acc, caustics: &[Caustic]) -> SafetyReport {
    let mut rep = SafetyReport::default();

    // ---------------- damage ----------------
    for c in caustics {
        rep.damage.extend(surface_damage(scene, world, c, 0));
    }
    for d in &rep.damage {
        if d.level != "ok" {
            rep.warnings.push(format!(
                "🔥 {}: {} on {} is {:.3e} {} = {:.0} % of the scaled LIDT ({:.3e} {}) — {}",
                d.source_id, d.kind, d.surface, d.value, d.unit, d.ratio * 100.0, d.threshold, d.unit, d.level
            ));
        }
    }

    // ---------------- B-integral ----------------
    for c in caustics {
        let lam_m = c.wavelength_nm * 1e-9;
        let k0 = 2.0 * PI / lam_m;
        let mut total = 0.0;
        let mut per: Vec<(String, f64)> = vec![];
        let mut media: Vec<(String, f64)> = vec![]; // (medium, n2)
        for w in c.samples.windows(2) {
            let (a, b) = (&w[0], &w[1]);
            if a.medium != b.medium || a.n2 <= 0.0 {
                continue;
            }
            let ds = (b.s - a.s) * 1e-3;
            let i = 0.5 * (a.intensity_w_cm2 + b.intensity_w_cm2) * 1e4;
            let db = k0 * a.n2 * i * ds;
            total += db;
            let key = a.medium_element.clone().unwrap_or_else(|| format!("{} path", a.medium));
            match per.iter_mut().find(|p| p.0 == key) {
                Some(p) => p.1 += db,
                None => per.push((key, db)),
            }
            if !media.iter().any(|m| m.0 == a.medium) {
                media.push((a.medium.clone(), a.n2));
            }
        }
        let mut sf = vec![];
        for (m, n2) in &media {
            let n0 = crate::material::catalog()
                .into_iter()
                .chain(scene.materials.iter().cloned())
                .find(|x| x.name == *m)
                .map(|x| x.index(c.wavelength_nm * 1e-3).re)
                .unwrap_or(1.5);
            let pcr = 3.77 * lam_m * lam_m / (8.0 * PI * n0 * n2);
            if c.peak_power_w > pcr {
                sf.push((m.clone(), pcr));
            }
        }
        per.sort_by(|a, b| b.1.total_cmp(&a.1));
        let lvl = if total >= 3.0 { "severe" } else if total >= 1.0 { "caution" } else { "ok" };
        if lvl != "ok" {
            rep.warnings.push(format!(
                "∿ {}: B-integral {:.2} rad ({}) — nonlinear phase distorts the beam (self-focusing, spectral broadening); largest contribution: {} ({:.2} rad)",
                c.source_id,
                total,
                lvl,
                per.first().map(|p| p.0.as_str()).unwrap_or("-"),
                per.first().map(|p| p.1).unwrap_or(0.0)
            ));
        }
        for (m, pcr) in &sf {
            if m != "Air" {
                rep.warnings.push(format!("∿ {}: peak power {:.2e} W exceeds the self-focusing critical power of {m} ({:.2e} W)", c.source_id, c.peak_power_w, pcr));
            }
        }
        rep.b_integral.push(BIntegral { source_id: c.source_id.clone(), peak_power_w: c.peak_power_w, total_rad: total, contributions: per, self_focusing: sf, level: lvl.into() });
    }

    // ---------------- thermal lensing ----------------
    for el in &world.elements {
        let heat = acc.heat[el.scene_index];
        if heat <= 0.0 {
            continue;
        }
        let spec = &scene.elements[el.scene_index];
        if matches!(spec.kind, ElementKind::Mirror { .. } | ElementKind::BeamDump { .. } | ElementKind::Detector { .. } | ElementKind::Aperture { .. }) {
            continue;
        }
        // first medium owned by the element (its glass)
        let Some(med) = world.media.iter().find(|m| m.owner == Some(el.scene_index)) else { continue };
        // beam radius at the element: strongest caustic that passes through it
        // (radius mm, absolute power W, wavelength µm) of the strongest beam through it
        let mut w: Option<(f64, f64, f64)> = None;
        for c in caustics {
            let p_src = world.sources.iter().find(|s| s.id == c.source_id).map_or(0.0, |s| s.power);
            if let Some(sb) = c.surfaces.iter().find(|s| s.element_id == el.id) {
                let r = (sb.wx * sb.wy).sqrt();
                let p = sb.power_in * p_src;
                if w.is_none_or(|x| p > x.1) {
                    w = Some((r, p, c.wavelength_nm * 1e-3));
                }
            }
        }
        let (k, dndt) = (med.mat.thermal.as_ref().map(|t| t.conductivity), med.mat.dn_dt);
        let Some((wr, _, lam_um)) = w else { continue };
        let (Some(k), Some(dndt)) = (k, dndt) else {
            if heat > 1e-3 {
                rep.thermal_lens.push(ThermalLens {
                    element_id: el.id.clone(),
                    heat_w: heat,
                    beam_radius_mm: wr,
                    focal_length_mm: f64::NAN,
                    opd_waves: f64::NAN,
                    level: "unknown".into(),
                    note: format!("no thermal conductivity / dn/dT for {}", med.mat.name),
                });
            }
            continue;
        };
        let w_m = wr * 1e-3;
        let f_m = PI * k * w_m * w_m / (heat * dndt);
        let opd_waves = heat * dndt / (2.0 * PI * k) / (lam_um * 1e-6);
        let lvl = if opd_waves.abs() >= 0.25 { "significant" } else if opd_waves.abs() >= 1.0 / 14.0 { "noticeable" } else { "ok" };
        if lvl != "ok" {
            rep.warnings.push(format!(
                "🌡 {}: thermal lens f ≈ {:.3e} mm from {:.3e} W absorbed (wavefront error ≈ {:.2} waves) — {}",
                el.name, f_m * 1e3, heat, opd_waves, lvl
            ));
        }
        rep.thermal_lens.push(ThermalLens { element_id: el.id.clone(), heat_w: heat, beam_radius_mm: wr, focal_length_mm: f_m * 1e3, opd_waves, level: lvl.into(), note: String::new() });
    }
    rep
}
