//! Ghost-focus safety analysis.
//!
//! The dominant-path caustic misses foci formed by weaker branches, e.g. the back-reflection
//! of a lens surface focusing in air or inside the glass. Here every beam path of a laser
//! source that carries at least `settings.ghost.min_power` of the source power is enumerated
//! (depth-first through reflection/transmission splits and grating orders), the strongest
//! `max_paths` are kept, and each gets its own second-moment caustic (same model as the main
//! beam: first-order optics through the exact geometry, so foci of aberrated ghosts are upper
//! estimates). Along each path:
//! * in air: peak irradiance vs the air-breakdown thresholds (as for the main beam);
//! * inside optics (all paths, including the main beam): peak irradiance vs the bulk damage
//!   threshold — the element's override, else the material's published value — for 1–100 ns
//!   pulses at a measured wavelength within 1.5× (nearest one); a multimode laser lowers the
//!   threshold 4× (Smith & Do, Appl. Opt. 47, 4812 (2008), measured on fused silica);
//! * surfaces after the path leaves the main beam: datasheet surface LIDT.

use crate::breakdown::air_thresholds;
use crate::build::{ResolvedCoating, SourceGeom, SurfKind, World};
use crate::gaussian::{Branch, Caustic, PARAXIAL_LIMIT_RAD, caustic_along_aberrated, chief_path, enumerate_paths};
use crate::material::BulkLidt;
use crate::safety::{DamageCheck, level, surface_damage};
use crate::scene::{Emission, Scene};
use rayon::prelude::*;
use serde::Serialize;

/// Interactions explored per source when enumerating paths.
const MAX_NODES: usize = 20_000;
/// Margin outside the measured AOI range of a tabulated coating before warning (deg).
const AOI_MARGIN_DEG: f64 = 5.0;

#[derive(Clone, Debug, Serialize)]
pub struct GhostFocus {
    pub source_id: String,
    /// Reflections / orders that make up the path ("main beam" for the dominant path).
    pub path: String,
    pub main_beam: bool,
    /// Fraction of the source power at this point.
    pub power_fraction: f64,
    pub pos: [f64; 3],
    /// "Air" (ambient) or the medium inside an element.
    pub medium: String,
    pub element_id: Option<String>,
    /// True if the maximum is a waist inside the segment (not at its ends).
    pub is_focus: bool,
    pub w_major_mm: f64,
    pub w_minor_mm: f64,
    pub intensity_w_cm2: f64,
    /// Peak fluence for pulsed sources.
    pub fluence_j_cm2: Option<f64>,
    pub threshold_w_cm2: Option<f64>,
    pub ratio: Option<f64>,
    /// air: "ok" | "caution" | "likely"; bulk: "ok" | "caution" | "damage likely"; "unchecked"
    pub level: String,
    pub note: String,
    /// Path polyline (only for flagged foci).
    pub path_points: Vec<[f64; 3]>,
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct GhostReport {
    pub foci: Vec<GhostFocus>,
    /// Surface LIDT checks on ghost paths (after they leave the main beam).
    pub damage: Vec<DamageCheck>,
    pub paths_analysed: usize,
    /// Paths found above the cutoff (before limiting to `max_paths`).
    pub paths_found: usize,
    /// The path search stopped at its node limit.
    pub truncated: bool,
    pub min_power: f64,
    pub warnings: Vec<String>,
}

/// Bulk threshold for a pulse: (threshold W/cm², note) or Err(reason for no verdict).
fn bulk_threshold(list: &[BulkLidt], emission: &Emission, wl_nm: f64) -> Result<(f64, String), String> {
    let Emission::Pulsed { duration_s, single_longitudinal_mode, .. } = emission else {
        return Err("CW: published bulk thresholds are for ns pulses — not assessed".into());
    };
    if !(1e-9..=100e-9).contains(duration_s) {
        return Err(format!("{:.3e} s pulses are outside the 1–100 ns regime of the bulk criterion — not assessed", duration_s));
    }
    let Some(b) = list.iter().min_by(|a, b| (a.wl_nm / wl_nm).ln().abs().total_cmp(&(b.wl_nm / wl_nm).ln().abs())) else {
        return Err("no bulk damage threshold".into());
    };
    let off = (b.wl_nm / wl_nm).max(wl_nm / b.wl_nm);
    if off > 1.5 {
        return Err(format!("nearest published bulk threshold is at {:.0} nm (> 1.5× from {:.0} nm) — not assessed", b.wl_nm, wl_nm));
    }
    let mut thr = b.intensity_w_cm2;
    let mut note = format!("bulk threshold {:.2e} W/cm² ({:.0} nm, {:.0} ns; {})", b.intensity_w_cm2, b.wl_nm, b.pulse_s * 1e9, b.source);
    if !single_longitudinal_mode && b.slm {
        thr /= 4.0;
        note.push_str("; ÷4 for a multimode (unseeded) laser (Smith & Do 2008, measured on fused silica)");
    }
    Ok((thr, note))
}

pub fn analyse(scene: &Scene, world: &World, main: &[Caustic], step_mm: f64, escape_len: f64, cancel: &(dyn Fn() -> bool + Sync)) -> GhostReport {
    let gs = &scene.settings.ghost;
    let mut rep = GhostReport { min_power: gs.min_power, ..Default::default() };
    let air_ambient = world.media[0].mat.name.eq_ignore_ascii_case("Air");
    let bd = scene.settings.breakdown.as_ref();
    let mut caustics_for_aoi: Vec<Caustic> = vec![];
    let mut missing_bulk: Vec<String> = vec![];
    for (si, src) in world.sources.iter().enumerate() {
        if !matches!(src.geom, SourceGeom::Laser { .. }) || cancel() {
            continue;
        }
        let dominant = chief_path(world, si, None, escape_len).branches();
        let (mut paths, truncated) = enumerate_paths(world, si, gs.min_power, MAX_NODES);
        rep.truncated |= truncated;
        paths.retain(|(b, _)| *b != dominant);
        rep.paths_found += paths.len();
        paths.sort_by(|a, b| b.1.total_cmp(&a.1));
        paths.truncate(gs.max_paths);
        rep.paths_analysed += paths.len();
        // (branches, is main beam): the main beam is included for the bulk checks only
        let mut jobs: Vec<(Vec<Branch>, bool)> = vec![(dominant.clone(), true)];
        jobs.extend(paths.into_iter().map(|p| (p.0, false)));
        let done: Vec<(Caustic, String, bool, usize)> = jobs
            .par_iter()
            .filter_map(|(br, is_main)| {
                if cancel() {
                    return None;
                }
                let cp = chief_path(world, si, if *is_main { None } else { Some(br) }, escape_len);
                let descr = if *is_main { "main beam".to_string() } else { cp.describe(world) };
                // index of the first step that leaves the main beam
                let dev = br.iter().zip(&dominant).position(|(a, b)| a != b).unwrap_or(br.len().min(dominant.len()));
                Some((caustic_along_aberrated(world, si, cp, step_mm, escape_len, bd), descr, *is_main, dev))
            })
            .collect();
        let p_peak = src.emission.peak_power(src.power);
        let fluence_per_intensity = match &src.emission {
            // F = 2E/(πw²) and I = 2·P_peak/(πw²) ⇒ F/I = E/P_peak
            Emission::Pulsed { rep_rate_hz, .. } => Some(src.power / rep_rate_hz.max(1e-30) / p_peak.max(1e-300) * 1.0),
            Emission::Cw => None,
        };
        let (air_likely, air_caution) = match bd {
            Some(o) => (o.likely_w_cm2, o.caution_w_cm2),
            None => air_thresholds(src.emission.duration(), src.mean_wl_um),
        };
        let wl_nm = src.mean_wl_um * 1e3;
        for (c, descr, is_main, dev) in &done {
            // runs of samples in one medium; the maximum of each run. A ghost path is analysed
            // only from where it leaves the main beam (its earlier part is the main beam).
            let s_from = if *is_main { f64::NEG_INFINITY } else { c.surfaces.get(*dev).map_or(f64::INFINITY, |sb| sb.s) };
            // at the deviating surface the incoming segment's last sample and the ghost
            // segment's first share s: start at the last of them (samples are in path order)
            let mut i0 = c.samples.iter().position(|x| x.s >= s_from - 1e-9).unwrap_or(c.samples.len());
            while i0 + 1 < c.samples.len() && c.samples[i0 + 1].s <= c.samples[i0].s + 1e-12 {
                i0 += 1;
            }
            let s: Vec<&crate::gaussian::CausticSample> = c.samples[i0..].iter().collect();
            let mut i = 0;
            while i < s.len() {
                let mut j = i;
                while j + 1 < s.len() && s[j + 1].medium == s[i].medium && s[j + 1].medium_element == s[i].medium_element {
                    j += 1;
                }
                // aberration-aware irradiance where the ray fan was traced
                let ieff = |x: &crate::gaussian::CausticSample| x.intensity_aberrated_w_cm2.unwrap_or(x.intensity_w_cm2);
                let (k, smax) = s[i..=j].iter().enumerate().max_by(|a, b| ieff(a.1).total_cmp(&ieff(b.1))).map(|(k, x)| (i + k, *x)).unwrap();
                let i_eff = ieff(smax);
                let [w_a, w_b] = smax.w_aberrated.unwrap_or([smax.w_major, smax.w_minor]);
                let in_air = smax.medium_element.is_none();
                let is_focus = k > i && k < j;
                i = j + 1;
                if in_air && (*is_main || !air_ambient) {
                    continue; // main-beam air breakdown is checked by the caustic itself; vacuum: none
                }
                let fluence = fluence_per_intensity.map(|r| i_eff * r);
                // power fraction at the sample ≈ I·π·w₁w₂/(2·P_peak)
                let pf = smax.intensity_w_cm2 * std::f64::consts::PI * smax.w_major * smax.w_minor / (2.0 * p_peak.max(1e-300) * 100.0) * smax.aperture_fraction.unwrap_or(1.0);
                let mut f = GhostFocus {
                    source_id: c.source_id.clone(),
                    path: descr.clone(),
                    main_beam: *is_main,
                    power_fraction: pf,
                    pos: smax.pos,
                    medium: smax.medium.clone(),
                    element_id: smax.medium_element.clone(),
                    is_focus,
                    w_major_mm: w_a,
                    w_minor_mm: w_b,
                    intensity_w_cm2: i_eff,
                    fluence_j_cm2: fluence,
                    threshold_w_cm2: None,
                    ratio: None,
                    level: "unchecked".into(),
                    note: String::new(),
                    path_points: vec![],
                };
                if in_air {
                    let r = i_eff / air_likely;
                    f.threshold_w_cm2 = Some(air_likely);
                    f.ratio = Some(r);
                    f.level = if i_eff >= air_likely { "likely" } else if i_eff >= air_caution { "caution" } else { "ok" }.into();
                    f.note = format!("air thresholds ≈{:.1e} (likely) / {:.1e} W/cm² (caution, dust-seeded)", air_likely, air_caution);
                } else {
                    let el_id = smax.medium_element.clone().unwrap();
                    let spec = scene.elements.iter().find(|e| e.id == el_id);
                    let over = spec.and_then(|e| e.lidt.as_ref()).and_then(|l| l.bulk.clone());
                    let mat = world.media.iter().find(|m| m.mat.name == smax.medium).map(|m| &m.mat);
                    let list: Vec<BulkLidt> = match (&over, mat) {
                        (Some(o), _) => vec![o.clone()],
                        (None, Some(m)) => m.bulk_lidt.clone(),
                        _ => vec![],
                    };
                    match bulk_threshold(&list, &src.emission, wl_nm) {
                        Ok((thr, note)) => {
                            let r = i_eff / thr;
                            f.threshold_w_cm2 = Some(thr);
                            f.ratio = Some(r);
                            f.level = level(r);
                            f.note = if over.is_some() { format!("element override: {note}") } else { note };
                        }
                        Err(why) => {
                            f.note = why.clone();
                            if list.is_empty() && matches!(src.emission, Emission::Pulsed { .. }) && is_focus {
                                let m = format!("{} in {} ({})", smax.medium, spec.map(|e| e.name.as_str()).unwrap_or(&el_id), c.source_id);
                                if !missing_bulk.contains(&m) {
                                    missing_bulk.push(m);
                                }
                            }
                        }
                    }
                    // whole-beam self-focusing makes the Gaussian estimate a lower bound
                    let p_here = p_peak * pf;
                    if let (Some(n2), Some(m)) = (mat.and_then(|m| m.n2_m2_w), mat) {
                        let lam = src.mean_wl_um * 1e-6;
                        let n0 = m.index(src.mean_wl_um).re;
                        let pcr = 3.77 * lam * lam / (8.0 * std::f64::consts::PI * n0 * n2);
                        if p_here > pcr {
                            f.note.push_str(&format!("; peak power {:.2e} W exceeds the self-focusing critical power {:.2e} W — the real intensity is higher than this estimate", p_here, pcr));
                        }
                    }
                }
                if let Some(fr) = smax.aperture_fraction.filter(|f| *f < 0.99) {
                    f.note.push_str(&format!("; {:.1} % of this beam is clipped by clear apertures along its path", 100.0 * (1.0 - fr)));
                }
                if smax.intensity_aberrated_w_cm2.is_some() && i_eff < 0.99 * smax.intensity_w_cm2 {
                    f.note.push_str(&format!("; aberrations and aperture clipping of the real ray fan included (first-order estimate {:.2e} W/cm²)", smax.intensity_w_cm2));
                }
                if smax.half_angle_rad > PARAXIAL_LIMIT_RAD {
                    f.note.push_str(&format!("; non-paraxial focus (far-field half-angle {:.2} rad > {PARAXIAL_LIMIT_RAD}): estimate only", smax.half_angle_rad));
                }
                rep.foci.push(f);
            }
            if !is_main {
                // surfaces after the path left the main beam (the deviating surface itself sees the main beam)
                for d in surface_damage(scene, world, c, dev + 1) {
                    let mut d = d;
                    d.note = format!("ghost path: {descr}{}{}", if d.note.is_empty() { "" } else { "; " }, d.note);
                    match rep.damage.iter_mut().find(|x| x.element_id == d.element_id && x.surface == d.surface && x.kind == d.kind && x.source_id == d.source_id) {
                        Some(x) if x.ratio >= d.ratio => {}
                        Some(x) => *x = d,
                        None => rep.damage.push(d),
                    }
                }
            }
        }
        // keep flagged paths' polylines for display
        for f in rep.foci.iter_mut().filter(|f| f.source_id == src.id && f.path_points.is_empty() && matches!(f.level.as_str(), "caution" | "likely" | "damage likely")) {
            if let Some((c, ..)) = done.iter().find(|(_, d, m, _)| *d == f.path && *m == f.main_beam) {
                f.path_points = c.path_points.clone();
            }
        }
        caustics_for_aoi.extend(done.into_iter().map(|d| d.0));
    }
    // identical points reached by several paths (shared prefixes): keep one
    rep.foci.sort_by(|a, b| b.intensity_w_cm2.total_cmp(&a.intensity_w_cm2));
    let mut seen: Vec<(String, Option<String>, [i64; 3])> = vec![];
    rep.foci.retain(|f| {
        let key = (f.source_id.clone(), f.element_id.clone(), f.pos.map(|x| (x * 1e3).round() as i64));
        if seen.contains(&key) {
            false
        } else {
            seen.push(key);
            true
        }
    });
    // most critical first: by ratio where judged, then by intensity
    rep.foci.sort_by(|a, b| b.ratio.unwrap_or(-1.0).total_cmp(&a.ratio.unwrap_or(-1.0)).then(b.intensity_w_cm2.total_cmp(&a.intensity_w_cm2)));

    // ---- warnings ----
    for f in &rep.foci {
        let p = f.pos;
        match (f.element_id.is_none(), f.level.as_str()) {
            (true, "likely" | "caution") => rep.warnings.push(format!(
                "⚡ {}: ghost focus in air ({}, {:.2e} of the power) at ({:.1}, {:.1}, {:.1}) mm reaches {:.2e} W/cm² — {}",
                f.source_id, f.path, f.power_fraction, p[0], p[1], p[2], f.intensity_w_cm2, if f.level == "likely" { "AIR BREAKDOWN LIKELY" } else { "ionisation risk (dust-seeded level)" }
            )),
            (false, "damage likely" | "caution") => rep.warnings.push(format!(
                "🔥 {}: {} inside {} ({}) at ({:.1}, {:.1}, {:.1}) mm reaches {:.2e} W/cm² = {:.0} % of the bulk damage threshold — {}",
                f.source_id, if f.main_beam { "main beam".to_string() } else { format!("ghost focus ({})", f.path) }, f.element_id.as_deref().unwrap_or(""), f.medium, p[0], p[1], p[2], f.intensity_w_cm2, 100.0 * f.ratio.unwrap_or(0.0), f.level
            )),
            _ => {}
        }
    }
    for m in missing_bulk {
        rep.warnings.push(format!("🔥 no bulk damage threshold for {m}: a beam focuses inside it but no damage verdict is given (set one in the element's damage-threshold editor)"));
    }
    for d in &rep.damage {
        if d.level != "ok" {
            rep.warnings.push(format!("🔥 {}: {} on {} is {:.3e} {} = {:.0} % of the scaled LIDT — {} ({})", d.source_id, d.kind, d.surface, d.value, d.unit, d.ratio * 100.0, d.level, d.note));
        }
    }
    if rep.truncated {
        rep.warnings.push(format!("ghost analysis: the path search stopped after {MAX_NODES} interactions; raise the cutoff (Settings → Ghost paths) for a complete search"));
    }
    if rep.paths_found > rep.paths_analysed {
        rep.warnings.push(format!("ghost analysis: {} paths above {:.0e} of the source power, only the {} strongest were checked", rep.paths_found, gs.min_power, rep.paths_analysed));
    }
    // tabulated coatings met far outside their measured angles
    let mut aoi_warned: Vec<(usize, String)> = vec![];
    for c in main.iter().chain(caustics_for_aoi.iter()) {
        for sb in &c.surfaces {
            let Some(s) = world.surfaces.get(sb.surf) else { continue };
            let SurfKind::Interface { coating: ResolvedCoating::Tabulated(m), .. } = &s.kind else { continue };
            let [lo, hi] = m.aoi_range_deg;
            if !sb.aoi_air_deg.is_finite() || (sb.aoi_air_deg >= lo - AOI_MARGIN_DEG && sb.aoi_air_deg <= hi + AOI_MARGIN_DEG) {
                continue;
            }
            if aoi_warned.iter().any(|w| w.0 == sb.surf) {
                continue;
            }
            let model = if m.kind == crate::scene::TabulatedKind::Metal {
                "Fresnel extrapolation of the bulk metal".to_string()
            } else {
                let origin = |q: usize| match m.n_eff_origin[q] {
                    crate::tabcoat::NEffOrigin::Fitted => "fitted",
                    crate::tabcoat::NEffOrigin::User => "set",
                    crate::tabcoat::NEffOrigin::Assumed => "assumed",
                };
                format!("blue shift with n_eff {:.2} (s, {}) / {:.2} (p, {})", m.n_eff[0], origin(0), m.n_eff[1], origin(1))
            };
            let msg = format!("coating '{}' on {} is met at {:.1}° AOI, outside its measured {:.0}–{:.0}° by more than {AOI_MARGIN_DEG:.0}° ({}): R/T are extrapolated", m.name, s.name, sb.aoi_air_deg, lo, hi, model);
            aoi_warned.push((sb.surf, msg.clone()));
            rep.warnings.push(msg);
        }
    }
    rep
}
