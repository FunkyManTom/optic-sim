//! Integration of frequency conversion into the beamline.
//!
//! For every nonlinear crystal the beams arriving along their dominant path are taken from the
//! beam caustics (second-moment matrix, power, chief polarisation at the entry face). The
//! conversion is computed with `nlo::solve`; the generated beam becomes a new laser source
//! at the exit face (waist, waist position, M², walk-off offset/tilt, pulse length and
//! polarisation from the solution) and the fundamentals are depleted where they enter the
//! crystal. Cascades (e.g. SHG followed by SFG for the third harmonic) are resolved by
//! repeating until no new beams appear.

use crate::build::{SourceDef, SourceGeom, World};
use crate::gaussian::{Caustic, SurfaceBeam, caustics};
use crate::material::Material;
use crate::math::{Frame, Mat3, Vec3, c};
use crate::nlo::{self, InputBeam, NloResult, Pol, Process};
use crate::scene::{ElementKind, Emission, PulseShape, Scene};
use crate::spectrum::Spectrum;
use serde::Serialize;
use std::f64::consts::PI;

/// Local transmitted fraction of one input source's power (entry-face grid).
#[derive(Clone, Debug)]
pub struct DepMap {
    pub source: usize,
    pub origin: Vec3,
    pub u: [Vec3; 2],
    pub d: f64,
    pub n: usize,
    /// per-cell factor (empty = uniform `mean`)
    pub values: Vec<f64>,
    pub mean: f64,
}

impl DepMap {
    pub fn at(&self, p: Vec3) -> f64 {
        if self.values.is_empty() {
            return self.mean;
        }
        let v = p - self.origin;
        let gx = (v.dot(self.u[0]) / self.d + (self.n / 2) as f64).round();
        let gy = (v.dot(self.u[1]) / self.d + (self.n / 2) as f64).round();
        if gx < 0.0 || gy < 0.0 || gx >= self.n as f64 || gy >= self.n as f64 {
            return 1.0;
        }
        self.values[gy as usize * self.n + gx as usize]
    }
}

#[derive(Clone, Debug)]
pub struct Conversion {
    pub crystal: usize,
    pub medium: usize,
    pub maps: Vec<DepMap>,
}

#[derive(Clone, Debug, Serialize)]
pub struct ConversionReport {
    pub crystal_id: String,
    pub process: String,
    pub inputs: Vec<String>,
    pub input_wavelengths_nm: Vec<f64>,
    pub output_source_id: String,
    pub output_wavelength_nm: f64,
    pub input_avg_power_w: f64,
    pub output_avg_power_w: f64,
    pub efficiency: f64,
    pub theta_deg: f64,
    pub delta_k_l_rad: f64,
    pub d_eff_pm_v: f64,
    pub walkoff_mrad: f64,
    pub acceptance_nm: f64,
    pub output_w0_mm: [f64; 2],
    pub output_m2: [f64; 2],
    pub output_pulse_s: Option<f64>,
    pub notes: Vec<String>,
}

fn pulse_slices(em: &Emission) -> Vec<(f64, f64, f64)> {
    match em {
        Emission::Cw | Emission::Pulsed { shape: PulseShape::Square, .. } => vec![(0.0, 1.0, 1.0)],
        Emission::Pulsed { duration_s, shape, .. } => {
            let k = 9;
            let (span, f): (f64, Box<dyn Fn(f64) -> f64>) = match shape {
                PulseShape::Gaussian => {
                    let sig = duration_s / (2.0 * (2.0 * 2f64.ln()).sqrt());
                    (3.2 * sig, Box::new(move |t: f64| (-t * t / (2.0 * sig * sig)).exp()))
                }
                _ => {
                    let t0 = duration_s / 1.7627;
                    (3.5 * t0, Box::new(move |t: f64| 1.0 / (t / t0).cosh().powi(2)))
                }
            };
            let dt = 2.0 * span / (k - 1) as f64;
            (0..k).map(|i| {
                let t = -span + i as f64 * dt;
                (t, f(t), dt)
            }).collect()
        }
    }
}

/// Second moments (reduced) on one axis → (q in the medium, M²).
fn q_from_v(v: &[[f64; 4]; 4], ax: usize, n: f64, lam_um: f64) -> (num_complex::Complex64, f64) {
    let (sxx, sxu, suu) = (v[ax][ax], v[ax][ax + 2], v[ax + 2][ax + 2].max(1e-30));
    let lw = -n * sxu / suu; // distance to the waist (physical, in the medium)
    let s0 = (sxx - sxu * sxu / suu).max(1e-30);
    let zr = n * s0.sqrt() / suu.sqrt();
    let m2 = (4.0 * PI / (lam_um * 1e-3) * (sxx * suu - sxu * sxu).max(0.0).sqrt()).max(1.0);
    (c(-lw, -zr), m2)
}

fn group_index(mat: &Material, pol: Pol, lam: f64, axis: Vec3) -> f64 {
    let h = 1e-4;
    let n = nlo::n_mode(mat, pol, lam, axis);
    let dn = (nlo::n_mode(mat, pol, lam + h, axis) - nlo::n_mode(mat, pol, lam - h, axis)) / (2.0 * h);
    n - lam * dn
}

struct Entry<'a> {
    src: usize,
    sb: &'a SurfaceBeam,
    exit: Option<&'a SurfaceBeam>,
    lam_um: f64,
}

pub fn apply(world: &mut World, scene: &Scene, step_mm: f64, escape_len: f64, cancel: &(dyn Fn() -> bool + Sync)) -> (Vec<ConversionReport>, Vec<String>) {
    let mut reports = vec![];
    let mut warnings = vec![];
    let crystals: Vec<usize> = scene.elements.iter().enumerate().filter(|(i, e)| e.enabled && matches!(e.kind, ElementKind::NonlinearCrystal { .. }) && world.elem_of[*i].is_some()).map(|(i, _)| i).collect();
    if crystals.is_empty() {
        return (reports, warnings);
    }
    let mut done: Vec<usize> = vec![];
    for _round in 0..=crystals.len() {
        if cancel() {
            break;
        }
        let cs: Vec<Caustic> = caustics(world, step_mm, escape_len, None);
        let mut new_sources: Vec<SourceDef> = vec![];
        let mut new_convs: Vec<Conversion> = vec![];
        for &ci in &crystals {
            if done.contains(&ci) {
                continue;
            }
            let spec = &scene.elements[ci];
            let ElementKind::NonlinearCrystal { length_mm, phi_deg, process, d_eff_pm_v, grid, .. } = &spec.kind else { continue };
            let el = &world.elements[world.elem_of[ci].unwrap()];
            let Some(med) = world.media.iter().position(|m| m.owner == Some(ci)) else { continue };
            let mat = world.media[med].mat.clone();
            let axis_w = world.media[med].optic_axis.unwrap_or(Vec3::Z);
            // beams entering this crystal
            let mut entries: Vec<Entry> = vec![];
            for (k, cst) in cs.iter().enumerate() {
                let idx = cst.surfaces.iter().position(|s| s.element_id == el.id && s.branch == "transmitted" && s.medium == med);
                if let Some(i) = idx {
                    let exit = cst.surfaces[i + 1..].iter().find(|s| s.element_id == el.id && s.medium != med);
                    entries.push(Entry { src: k, sb: &cst.surfaces[i], exit, lam_um: cst.wavelength_nm * 1e-3 });
                }
            }
            let (proc_, label) = match process.as_str() {
                "shg_i" => (Process::Shg { type_one: true }, "SHG type I"),
                "shg_ii" => (Process::Shg { type_one: false }, "SHG type II"),
                "sfg_i" => (Process::Sfg { type_one: true }, "SFG type I"),
                "sfg_ii" => (Process::Sfg { type_one: false }, "SFG type II"),
                p => {
                    warnings.push(format!("{}: unknown process '{p}'", spec.id));
                    done.push(ci);
                    continue;
                }
            };
            let shg = matches!(proc_, Process::Shg { .. });
            entries.sort_by(|a, b| b.sb.power_in.total_cmp(&a.sb.power_in));
            let chosen: Vec<&Entry> = if shg {
                entries.iter().take(1).collect()
            } else {
                // two beams of different wavelength (strongest of each)
                let mut v: Vec<&Entry> = vec![];
                for e in &entries {
                    if v.iter().all(|x| (x.lam_um - e.lam_um).abs() > 1e-6) {
                        v.push(e);
                    }
                    if v.len() == 2 {
                        break;
                    }
                }
                v
            };
            if chosen.len() < if shg { 1 } else { 2 } {
                continue; // maybe a later round provides the second beam
            }
            if chosen.iter().any(|e| e.exit.is_none()) {
                warnings.push(format!("{}: the beam does not leave the crystal through its exit face — no conversion computed", spec.id));
                done.push(ci);
                continue;
            }
            let ent = chosen[0];
            let (e1, e2) = ent.sb.basis;
            let dir = ent.sb.dir;
            let axis_b = Vec3::new(axis_w.dot(e1), axis_w.dot(e2), axis_w.dot(dir)).normalize();
            let theta = axis_b.z.abs().min(1.0).acos();
            // polarisations of the process
            let negative = mat.index_e(1.0).map(|ne| ne.re < mat.index(1.0).re).unwrap_or(true);
            let type_one = matches!(proc_, Process::Shg { type_one: true } | Process::Sfg { type_one: true });
            let (pa, pb) = match (negative, type_one) {
                (true, true) => (Pol::O, Pol::O),
                (true, false) => (Pol::O, Pol::E),
                (false, true) => (Pol::E, Pol::E),
                (false, false) => (Pol::O, Pol::E),
            };
            let o_dir = dir.cross(axis_w).normalize();
            let frac = |e: &Entry, pol: Pol| -> f64 {
                if world.sources[e.src].jones.is_none() {
                    return 0.5;
                }
                let fo = e.sb.e.proj(o_dir).norm_sqr() / e.sb.e.norm2().max(1e-300);
                if pol == Pol::O { fo } else { 1.0 - fo }
            };
            // type II SFG: the beam polarised mostly along o is the ordinary input
            let mut chosen = chosen;
            if !shg && pa != pb && frac(chosen[0], pa) * frac(chosen[1], pb) < frac(chosen[1], pa) * frac(chosen[0], pb) {
                chosen.swap(0, 1);
            }
            // an input mostly in the wrong polarisation converts little: say so explicitly
            {
                let need: Vec<(usize, Pol)> = if shg { if type_one { vec![(0, pa)] } else { vec![(0, pa), (0, pb)] } } else { vec![(0, pa), (1, pb)] };
                for (i, pol) in need {
                    let f = frac(chosen[i], pol);
                    if world.sources[chosen[i].src].jones.is_some() && f < 0.5 {
                        warnings.push(format!(
                            "∿ {}: only {:.2} % of {} is {}-polarised as {} needs — rotate the input polarisation or the crystal about the beam (axis azimuth)",
                            spec.id, 100.0 * f, world.sources[chosen[i].src].id, if pol == Pol::O { "ordinary (o)" } else { "extraordinary (e)" }, label
                        ));
                    }
                }
            }
            let srcs: Vec<&SourceDef> = chosen.iter().map(|e| &world.sources[e.src]).collect();
            let peak = |i: usize| srcs[i].emission.peak_power(srcs[i].power);
            let mk_beam = |e: &Entry, pol: Pol, i: usize| -> InputBeam {
                let n = nlo::n_mode(&mat, pol, e.lam_um, axis_b);
                let (qx, mx) = q_from_v(&e.sb.v, 0, n, e.lam_um);
                let (qy, my) = q_from_v(&e.sb.v, 1, n, e.lam_um);
                InputBeam { lam_um: e.lam_um, power_w: peak(i) * e.sb.power_in * frac(e, pol), q: [qx, qy], m2: [mx, my] }
            };
            let beams: Vec<InputBeam> = if shg {
                if type_one { vec![mk_beam(ent, pa, 0)] } else { vec![mk_beam(ent, pa, 0), mk_beam(ent, pb, 0)] }
            } else {
                vec![mk_beam(chosen[0], pa, 0), mk_beam(chosen[1], pb, 1)]
            };
            let d_eff = d_eff_pm_v.unwrap_or_else(|| mat.chi2.as_ref().map(|x| x.d_eff(type_one && negative, theta, phi_deg.to_radians()).abs()).unwrap_or(0.0));
            if d_eff == 0.0 && mat.chi2.is_none() {
                warnings.push(format!("{}: no nonlinear coefficient for '{}' — set d_eff", spec.id, mat.name));
            } else if d_eff_pm_v.is_none() {
                if let Some(c) = &mat.chi2 {
                    let (pb, db) = (0..=360).map(|i| i as f64 * 0.5).map(|p| (p, c.d_eff(type_one && negative, theta, p.to_radians()).abs())).fold((0.0, -1.0), |a, b| if b.1 > a.1 + 1e-12 { b } else { a });
                    if d_eff < 0.5 * db {
                        warnings.push(format!(
                            "{}: d_eff = {:.3} pm/V at φ = {phi_deg}° — the crystal azimuth φ = {pb}° gives {:.3} pm/V",
                            spec.id, d_eff, db
                        ));
                    }
                }
            }
            let process_for_solver = if shg && !type_one { Process::Sfg { type_one: false } } else { proc_ };
            let setup = nlo::Setup {
                mat: &mat,
                axis: axis_b,
                length_mm: *length_mm,
                d_eff_pm_v: d_eff,
                process: process_for_solver,
                grid: *grid,
                slices: pulse_slices(&srcs[0].emission),
                realizations: 8,
                seed: scene.settings.seed,
            };
            let res: NloResult = nlo::solve(&setup, &beams);
            // ---- generated beam as a new source ----
            let exit = ent.exit.unwrap();
            let (x1, x2) = exit.basis;
            let origin = exit.pos + x1 * res.centroid_mm[0] + x2 * res.centroid_mm[1];
            let odir = (exit.dir + x1 * res.slope_rad[0] + x2 * res.slope_rad[1]).normalize();
            let (b1, b2) = crate::gaussian::basis(odir);
            let frame = Frame { origin, rot: Mat3::from_cols(b1, b2, odir) };
            // output polarisation: e (in the k–ĉ plane) or o (⟂ ĉ)
            let pc = if negative { Pol::E } else { Pol::O };
            let pol_w = if pc == Pol::O { odir.cross(axis_w).normalize() } else { (axis_w - odir * axis_w.dot(odir)).normalize() };
            let jones = [c(pol_w.dot(b1), 0.0), c(pol_w.dot(b2), 0.0)];
            let input_avg: f64 = beams.iter().zip(0..).map(|(b, i)| b.power_w / peak(if shg { 0 } else { i }).max(1e-300) * srcs[if shg { 0 } else { i }].power).sum();
            let out_avg = res.efficiency * input_avg;
            let lam3 = res.lam_out_um;
            let spectrum = match &srcs[0].spectrum {
                Spectrum::Gaussian { fwhm_nm, .. } if shg => Spectrum::Gaussian { center_nm: lam3 * 1e3, fwhm_nm: fwhm_nm / (2.0 * 2f64.sqrt()) },
                _ => Spectrum::Monochromatic { wl_nm: lam3 * 1e3 },
            };
            let emission = match (&srcs[0].emission, res.pulse_out_s) {
                // a harmonic inherits the fundamental's longitudinal-mode content
                (Emission::Pulsed { rep_rate_hz, shape, single_longitudinal_mode, .. }, Some(t)) => Emission::Pulsed { duration_s: t, rep_rate_hz: *rep_rate_hz, shape: *shape, single_longitudinal_mode: *single_longitudinal_mode },
                (e, _) => e.clone(),
            };
            let label_short = if shg { "SHG" } else { "SFG" };
            let new_id = format!("{} {} {:.1} nm", spec.id, label_short, lam3 * 1e3);
            let mut notes = res.notes.clone();
            // group-velocity mismatch for pulses
            if let Some(tau) = srcs[0].emission.duration() {
                let ng1 = group_index(&mat, pa, beams[0].lam_um, axis_b);
                let ng3 = group_index(&mat, pc, lam3, axis_b);
                let l_gvm = tau * 299_792_458.0e3 / (ng1 - ng3).abs().max(1e-12); // mm
                if *length_mm > 0.5 * l_gvm {
                    let note = format!("pulse walk-off length {:.3} mm is comparable to the crystal ({length_mm} mm): the quasi-static model overestimates conversion of these {:.2e} s pulses", l_gvm, tau);
                    warnings.push(format!("{}: {note}", spec.id));
                    notes.push(note);
                }
            }
            // spectral acceptance vs source linewidth
            if let Spectrum::Gaussian { fwhm_nm, .. } | Spectrum::Lorentzian { fwhm_nm, .. } = &srcs[0].spectrum {
                if *fwhm_nm > res.acceptance_nm {
                    let note = format!("source linewidth {:.3} nm exceeds the spectral acceptance {:.3} nm (monochromatic calculation overestimates conversion)", fwhm_nm, res.acceptance_nm);
                    warnings.push(format!("{}: {note}", spec.id));
                    notes.push(note);
                }
            }
            if out_avg > 0.0 {
                new_sources.push(SourceDef {
                    scene_index: ci,
                    id: new_id.clone(),
                    frame,
                    power: out_avg,
                    sampler: spectrum.sampler(),
                    mean_wl_um: lam3,
                    geom: SourceGeom::Laser { waist: [res.w0_mm[0].max(1e-6), res.w0_mm[1].max(1e-6)], waist_z: res.waist_z_mm, m2: res.m2 },
                    jones: Some(jones),
                    rays: srcs[0].rays,
                    emission,
                    spectrum,
                    generated_by: Some(format!("{label} in {}", spec.name)),
                });
            }
            // ---- depletion of the inputs ----
            let mut maps = vec![];
            let mk_map = |src: usize, f_part: f64, local: Option<&Vec<f64>>, t_other: f64, f_other: f64| {
                let values: Vec<f64> = match local {
                    Some(v) => v.iter().map(|t| (1.0 - f_part * (1.0 - t) - f_other * (1.0 - t_other)).clamp(0.0, 1.0)).collect(),
                    None => vec![],
                };
                DepMap { source: src, origin: ent.sb.pos, u: [e1, e2], d: res.grid_d_mm, n: res.grid, values, mean: 1.0 }
            };
            let t = &res.transmitted_fraction;
            if shg {
                let (fa, fb) = (frac(ent, pa), if type_one { 0.0 } else { frac(ent, pb) });
                let mut m = mk_map(ent.src, fa, Some(&res.depletion_map), t[1], fb);
                m.mean = (1.0 - fa * (1.0 - t[0]) - fb * (1.0 - t[1])).clamp(0.0, 1.0);
                maps.push(m);
            } else {
                let (fa, fb) = (frac(chosen[0], pa), frac(chosen[1], pb));
                let mut m0 = mk_map(chosen[0].src, fa, Some(&res.depletion_map), 1.0, 0.0);
                m0.mean = (1.0 - fa * (1.0 - t[0])).clamp(0.0, 1.0);
                let mut m1 = mk_map(chosen[1].src, 0.0, None, 1.0, 0.0);
                m1.mean = (1.0 - fb * (1.0 - t[1])).clamp(0.0, 1.0);
                maps.push(m0);
                maps.push(m1);
            }
            new_convs.push(Conversion { crystal: ci, medium: med, maps });
            reports.push(ConversionReport {
                crystal_id: spec.id.clone(),
                process: label.into(),
                inputs: chosen.iter().map(|e| world.sources[e.src].id.clone()).collect(),
                input_wavelengths_nm: chosen.iter().map(|e| e.lam_um * 1e3).collect(),
                output_source_id: new_id,
                output_wavelength_nm: lam3 * 1e3,
                input_avg_power_w: input_avg,
                output_avg_power_w: out_avg,
                efficiency: res.efficiency,
                theta_deg: theta.to_degrees(),
                delta_k_l_rad: res.delta_k_per_mm * length_mm,
                d_eff_pm_v: d_eff,
                walkoff_mrad: res.walkoff_mrad,
                acceptance_nm: res.acceptance_nm,
                output_w0_mm: res.w0_mm,
                output_m2: res.m2,
                output_pulse_s: res.pulse_out_s,
                notes,
            });
            done.push(ci);
        }
        if new_sources.is_empty() && new_convs.is_empty() {
            break;
        }
        world.sources.extend(new_sources);
        world.conversions.extend(new_convs);
    }
    (reports, warnings)
}
