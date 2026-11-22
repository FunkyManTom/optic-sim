//! Laser beam caustic (beam radius vs path length) along the dominant beam path.
//!
//! The chief ray is traced through the real 3D geometry, following the higher-power branch
//! at each split. Eight parabasal rays (±δ in x, y, u, v) are traced through the *same*
//! surface sequence, giving the local 4×4 ray-transfer matrix M (reduced slopes u = n·θ)
//! from the source plane to every interaction — including tilted/off-axis surfaces, so
//! astigmatism and image rotation are captured.
//!
//! The beam is described by its Wigner second-moment matrix V (4×4), which for a
//! Gaussian-Schell-model beam of any M² transforms exactly as V' = M V Mᵀ in first-order
//! optics (ISO 11146 second-moment beam propagation). Radii reported are 1/e² (= 2σ).

use crate::breakdown::{BreakdownAssessment, air_self_focusing_power, air_thresholds};
use crate::build::{AMBIENT, SourceGeom, SurfKind, World};
use crate::scene::BreakdownOverride;
use crate::math::{C64, CVec3, Vec3, c};
use crate::source::Ray;
use crate::trace::{grating_orders, interface_split};
use serde::Serialize;

#[derive(Clone, Copy, Debug)]
pub enum Branch {
    Reflect,
    Transmit,
    Order(i32),
    Pass,
}

#[derive(Clone, Debug, Serialize)]
pub struct CausticSample {
    /// Cumulative geometric path length along the chief ray (mm).
    pub s: f64,
    pub pos: [f64; 3],
    /// 1/e² radii along the horizontal-ish (x) and vertical-ish (y) transverse axes, mm.
    pub wx: f64,
    pub wy: f64,
    /// Principal (major/minor) 1/e² radii, mm.
    pub w_major: f64,
    pub w_minor: f64,
    /// Estimated peak intensity (W/cm²) = 2·P_peak·T / (π w_major w_minor).
    pub intensity_w_cm2: f64,
    /// Kerr index n₂ (m²/W) of the medium at this sample (0 if unknown).
    pub n2: f64,
    /// Element owning the medium (None = ambient).
    pub medium_element: Option<String>,
    /// Name of the medium.
    pub medium: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Waist {
    pub s: f64,
    pub pos: [f64; 3],
    pub axis: String,
    pub w0_mm: f64,
    /// Rayleigh range in the medium (mm).
    pub rayleigh_mm: f64,
    pub medium: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct SurfaceBeam {
    pub s: f64,
    pub surface: String,
    pub element_id: String,
    pub wx: f64,
    pub wy: f64,
    pub branch: String,
    /// Fraction of the source power incident on this surface along the dominant path.
    pub power_in: f64,
    /// Beam state just after the surface (for frequency conversion): second-moment matrix in
    /// (x, y, n·θx, n·θy) on the transverse basis `basis`, chief position/direction/field.
    #[serde(skip)]
    pub v: [[f64; 4]; 4],
    #[serde(skip)]
    pub pos: Vec3,
    #[serde(skip)]
    pub dir: Vec3,
    #[serde(skip)]
    pub basis: (Vec3, Vec3),
    #[serde(skip)]
    pub e: CVec3,
    #[serde(skip)]
    pub medium: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Caustic {
    pub source_id: String,
    pub wavelength_nm: f64,
    pub samples: Vec<CausticSample>,
    pub waists: Vec<Waist>,
    pub surfaces: Vec<SurfaceBeam>,
    pub path_points: Vec<[f64; 3]>,
    pub terminated_by: String,
    pub peak_power_w: f64,
    pub breakdown: Option<BreakdownAssessment>,
}

type M4 = [[f64; 4]; 4];

fn mmul(a: &M4, b: &M4) -> M4 {
    let mut r = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            r[i][j] = (0..4).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    r
}
fn transpose(a: &M4) -> M4 {
    let mut r = [[0.0; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            r[i][j] = a[j][i];
        }
    }
    r
}

/// Transverse basis ⟂ d: e1 horizontal (in the table plane), e2 "up".
pub fn basis(d: Vec3) -> (Vec3, Vec3) {
    let up = Vec3::Z - d * d.z;
    let e2 = if up.norm() > 1e-6 { up.normalize() } else { d.any_perp() };
    let e1 = e2.cross(d).normalize();
    (e1, e2)
}

struct Step {
    surf: usize,
    branch: Branch,
    pos: Vec3,
    dir: Vec3,
    medium: usize,
    /// Fraction of the source power carried along the dominant path after this step.
    t: f64,
    /// chief-ray polarisation after this step
    e: CVec3,
}

fn redirect(world: &World, surf: usize, pos_dir: (Vec3, Vec3), p_local: Vec3, medium: usize, wl: f64, br: Branch) -> (Vec3, usize) {
    let s = &world.surfaces[surf];
    let (_, d) = pos_dir;
    let n_w = s.frame.to_world_dir(s.shape.normal(p_local));
    match (&s.kind, br) {
        (SurfKind::Interface { m_neg, m_pos, .. }, Branch::Reflect | Branch::Transmit) => {
            let cosd = d.dot(n_w);
            let from_neg = cosd > 0.0;
            let (m_in, m_out) = if from_neg { (*m_neg, *m_pos) } else { (*m_pos, *m_neg) };
            let eta = if from_neg { -n_w } else { n_w };
            let ci = cosd.abs();
            if let Branch::Reflect = br {
                return ((d + eta * (2.0 * ci)).normalize(), m_in);
            }
            let mu = world.media[m_in].mat.index(wl).re / world.media[m_out].mat.index(wl).re;
            let k = 1.0 - mu * mu * (1.0 - ci * ci);
            if k <= 0.0 {
                return ((d + eta * (2.0 * ci)).normalize(), m_in);
            }
            ((d * mu + eta * (mu * ci - k.sqrt())).normalize(), m_out)
        }
        (SurfKind::Grating { lines_per_mm, reflective, eff, scale }, Branch::Order(m)) => {
            let ray = Ray { pos: Vec3::ZERO, dir: d, wl, e: CVec3::default(), power: 1.0, launch_power: 1.0, opl: 0.0, medium, depth: 0, order: 0, source: 0, record: false, kvec: None };
            let n = s.frame.rot.col(2);
            let g = s.frame.rot.col(0);
            let o = grating_orders(world, &ray, *lines_per_mm, *reflective, eff, *scale, n, g);
            match o.iter().find(|x| x.2 == m) {
                Some(x) => (x.0, medium),
                None => (d, medium),
            }
        }
        _ => (d, medium),
    }
}

pub fn caustics(world: &World, step_mm: f64, escape_len: f64, bd_override: Option<&BreakdownOverride>) -> Vec<Caustic> {
    let mut out = vec![];
    for (src_index, src) in world.sources.iter().enumerate() {
        let SourceGeom::Laser { waist, waist_z, m2 } = &src.geom else { continue };
        let wl = src.mean_wl_um;
        let n0 = world.media[AMBIENT].mat.index(wl).re;
        let lam0_mm = wl * 1e-3;

        // ---- chief ray along the dominant branch ----
        let jones: [C64; 2] = src.jones.unwrap_or([c(1.0, 0.0), c(0.0, 0.0)]);
        let ex = src.frame.rot.col(0);
        let ey = src.frame.rot.col(1);
        let mut chief = Ray {
            pos: src.frame.origin,
            dir: src.frame.rot.col(2),
            wl,
            e: CVec3::real_times(ex, jones[0]).add(&CVec3::real_times(ey, jones[1])).normalized(),
            power: 1.0,
            launch_power: 1.0,
            opl: 0.0,
            medium: AMBIENT,
            depth: 0,
            order: 0,
            source: 0,
            record: false,
            kvec: None,
        };
        let mut steps: Vec<Step> = vec![];
        let mut terminated = "escaped".to_string();
        let mut trans = 1.0;
        for _ in 0..256 {
            let Some(hit) = world.nearest(chief.pos, chief.dir) else { break };
            trans *= (-world.media[chief.medium].mat.alpha_per_mm(wl) * hit.t).exp();
            if world.mesh_of_hit(hit.surf).is_some() {
                terminated = format!("blocked by {}", world.surface_name(hit.surf));
                break;
            }
            let s = &world.surfaces[hit.surf];
            let p = chief.pos + chief.dir * hit.t;
            if s.shape.is_conical() {
                terminated = format!("{} is conical (axicon): a Gaussian caustic is not defined beyond it — use the ray / wave detectors", s.name);
                steps.push(Step { surf: hit.surf, branch: Branch::Pass, pos: p, dir: chief.dir, medium: chief.medium, t: 0.0, e: chief.e });
                break;
            }
            chief.pos = p;
            let n_w = s.frame.to_world_dir(s.shape.normal(hit.p_local));
            let (branch, next) = match &s.kind {
                SurfKind::Interface { .. } => {
                    let (sp, _) = interface_split(world, &chief, hit.surf, n_w);
                    let pr = sp.r.as_ref().map_or(0.0, |r| r.power);
                    let pt = sp.t.as_ref().map_or(0.0, |r| r.power);
                    if pr <= 0.0 && pt <= 0.0 {
                        terminated = format!("absorbed at {}", s.name);
                        steps.push(Step { surf: hit.surf, branch: Branch::Pass, pos: p, dir: chief.dir, medium: chief.medium, t: 0.0, e: chief.e });
                        break;
                    }
                    if pt >= pr { (Branch::Transmit, sp.t.unwrap()) } else { (Branch::Reflect, sp.r.unwrap()) }
                }
                SurfKind::Grating { lines_per_mm, reflective, eff, scale } => {
                    let n = s.frame.rot.col(2);
                    let o = grating_orders(world, &chief, *lines_per_mm, *reflective, eff, *scale, n, s.frame.rot.col(0));
                    let Some(best) = o.iter().max_by(|a, b| a.1.partial_cmp(&b.1).unwrap()) else {
                        terminated = format!("no propagating order at {}", s.name);
                        break;
                    };
                    let mut r = chief.clone();
                    r.dir = best.0;
                    r.power = best.1;
                    (Branch::Order(best.2), r)
                }
                SurfKind::Polarizer { axis_local, t_pass, t_block } => {
                    let ax = s.frame.to_world_dir(*axis_local);
                    let a = (ax - chief.dir * ax.dot(chief.dir)).normalize();
                    let b = chief.dir.cross(a);
                    let e2 = CVec3::real_times(a, chief.e.proj(a) * t_pass.sqrt()).add(&CVec3::real_times(b, chief.e.proj(b) * t_block.sqrt()));
                    let mut r = chief.clone();
                    r.power = e2.norm2();
                    if r.power <= 0.0 {
                        terminated = format!("blocked by {}", s.name);
                        break;
                    }
                    r.e = e2.normalized();
                    (Branch::Pass, r)
                }
                SurfKind::Detector { transparent: true, .. } => (Branch::Pass, chief.clone()),
                SurfKind::Detector { .. } | SurfKind::Absorber => {
                    terminated = format!("stopped at {}", s.name);
                    steps.push(Step { surf: hit.surf, branch: Branch::Pass, pos: p, dir: chief.dir, medium: chief.medium, t: 0.0, e: chief.e });
                    break;
                }
            };
            trans *= next.power;
            // depletion of this beam by frequency conversion in a crystal it enters
            if let Some(m) = world.conversion_into(next.medium, chief.medium, src_index) {
                trans *= m.mean;
            }
            chief = next;
            chief.pos = p;
            chief.power = 1.0;
            steps.push(Step { surf: hit.surf, branch, pos: p, dir: chief.dir, medium: chief.medium, t: trans, e: chief.e });
        }

        // ---- parabasal rays: ray-transfer matrices to each step ----
        let (dp, du) = (1e-3, 1e-5);
        let z0 = src.frame.rot.col(2);
        let (b1, b2) = (ex, ey);
        let mut mats: Vec<M4> = vec![[[0.0; 4]; 4]; steps.len()];
        let mut fail = false;
        for j in 0..4 {
            for sign in [1.0, -1.0] {
                let mut pos = src.frame.origin;
                let mut dir = z0;
                let h = if j < 2 { dp } else { du };
                match j {
                    0 => pos = pos + b1 * (h * sign),
                    1 => pos = pos + b2 * (h * sign),
                    2 => dir = (z0 + b1 * (h * sign / n0)).normalize(),
                    _ => dir = (z0 + b2 * (h * sign / n0)).normalize(),
                }
                let mut medium = AMBIENT;
                for (k, st) in steps.iter().enumerate() {
                    let s = &world.surfaces[st.surf];
                    let o = s.frame.to_local_point(pos);
                    let d = s.frame.to_local_dir(dir);
                    let mut ts = [0.0; 2];
                    let n = s.shape.intersect(o, d, &mut ts);
                    // choose the root closest to the chief's hit
                    let cl = s.frame.to_local_point(st.pos);
                    let best = ts[..n].iter().cloned().min_by(|a, b| ((o + d * *a) - cl).norm().partial_cmp(&((o + d * *b) - cl).norm()).unwrap());
                    let Some(t) = best else {
                        fail = true;
                        break;
                    };
                    let pl = o + d * t;
                    pos = s.frame.to_world_point(pl);
                    let (nd, nm) = redirect(world, st.surf, (pos, dir), pl, medium, wl, st.branch);
                    dir = nd;
                    medium = nm;
                    // transverse coordinates relative to the chief at this step
                    let n_med = world.media[st.medium].mat.index(wl).re;
                    let tt = (st.pos - pos).dot(st.dir) / dir.dot(st.dir);
                    let q = pos + dir * tt;
                    let (e1, e2) = basis(st.dir);
                    let dz = dir.dot(st.dir);
                    let v = [(q - st.pos).dot(e1), (q - st.pos).dot(e2), n_med * dir.dot(e1) / dz, n_med * dir.dot(e2) / dz];
                    for i in 0..4 {
                        mats[k][i][j] += sign * v[i] / (2.0 * h);
                    }
                }
                if fail {
                    break;
                }
            }
        }

        // ---- source second-moment matrix V0 in (x, y, u, v) ----
        let mut v0 = [[0.0; 4]; 4];
        for a in 0..2 {
            let sx2 = (waist[a] / 2.0).powi(2);
            let su = m2[a] * lam0_mm / (2.0 * std::f64::consts::PI * waist[a]);
            let su2 = su * su;
            let l = waist_z[a] / n0;
            v0[a][a] = sx2 + l * l * su2;
            v0[a][a + 2] = -l * su2;
            v0[a + 2][a] = -l * su2;
            v0[a + 2][a + 2] = su2;
        }
        // Source basis is the source's local x/y; express in the (horizontal, up) basis of the
        // initial direction so that all planes use the same convention.
        let (e1s, e2s) = basis(z0);
        let rot = [[e1s.dot(b1), e1s.dot(b2)], [e2s.dot(b1), e2s.dot(b2)]];
        let mut r4 = [[0.0; 4]; 4];
        for i in 0..2 {
            for j in 0..2 {
                r4[i][j] = rot[i][j];
                r4[i + 2][j + 2] = rot[i][j];
            }
        }
        let v0 = mmul(&mmul(&r4, &v0), &transpose(&r4));
        // matrices were measured in source-local (b1, b2) input coordinates
        let r4t = transpose(&r4);

        let mut samples = vec![];
        let mut waists = vec![];
        let mut surfaces = vec![];
        let mut path_points = vec![src.frame.origin.to_array()];
        let widths = |v: &M4| {
            let (a, b, d) = (v[0][0], v[0][1], v[1][1]);
            let tr = 0.5 * (a + d);
            let det = ((a - d) * 0.5).hypot(b);
            (2.0 * a.max(0.0).sqrt(), 2.0 * d.max(0.0).sqrt(), 2.0 * (tr + det).max(0.0).sqrt(), 2.0 * (tr - det).max(0.0).sqrt())
        };
        let free = |v: &M4, l: f64| {
            let mut t = [[0.0; 4]; 4];
            for i in 0..4 {
                t[i][i] = 1.0;
            }
            t[0][2] = l;
            t[1][3] = l;
            mmul(&mmul(&t, v), &transpose(&t))
        };
        // segments: (start pos, dir, length, V at start, medium, s0)
        let mut segs: Vec<(Vec3, Vec3, f64, M4, usize)> = vec![];
        let mut seg_t: Vec<f64> = vec![1.0];
        let first_len = steps.first().map_or(escape_len, |s| (s.pos - src.frame.origin).norm());
        segs.push((src.frame.origin, z0, first_len, v0, AMBIENT));
        if !fail {
            for (k, st) in steps.iter().enumerate() {
                let m = mmul(&mats[k], &r4t);
                let vk = mmul(&mmul(&m, &v0), &transpose(&m));
                let len = if k + 1 < steps.len() { (steps[k + 1].pos - st.pos).norm() } else if terminated == "escaped" { escape_len } else { 0.0 };
                segs.push((st.pos, st.dir, len, vk, st.medium));
                seg_t.push(st.t);
            }
        }
        let total: f64 = segs.iter().map(|s| s.2).sum();
        let step = step_mm.max(total / 4000.0).max(1e-3);
        let mut s_acc = 0.0;
        let p_peak = src.emission.peak_power(src.power);
        let mut best_i: Option<(f64, f64, Vec3)> = None; // (intensity, s, pos) in air
        for (si, (p0, d, len, v, med)) in segs.iter().enumerate() {
            let n = world.media[*med].mat.index(wl).re;
            let nsteps = (len / step).ceil().max(1.0) as usize;
            // refine sampling near a waist so the peak intensity is not missed
            let mut ls: Vec<f64> = (0..=nsteps).map(|i| len * i as f64 / nsteps as f64).collect();
            for ax in 0..2 {
                let (sxu, suu) = (v[ax][ax + 2], v[ax + 2][ax + 2]);
                if suu > 0.0 {
                    let lw = -n * sxu / suu;
                    if lw > 0.0 && lw < *len {
                        ls.push(lw);
                    }
                }
            }
            ls.sort_by(|a, b| a.partial_cmp(b).unwrap());
            for l in ls {
                let vs = free(v, l / n);
                let (wx, wy, wa, wb) = widths(&vs);
                // peak of a Gaussian with these second-moment radii: 2P/(πw₁w₂); mm² → cm²
                let i_cm2 = 2.0 * p_peak * seg_t[si] / (std::f64::consts::PI * wa.max(1e-6) * wb.max(1e-6)) * 100.0;
                let pos = *p0 + *d * l;
                if world.media[*med].mat.name.eq_ignore_ascii_case("Air") && best_i.is_none_or(|b| i_cm2 > b.0) {
                    best_i = Some((i_cm2, s_acc + l, pos));
                }
                let mm = &world.media[*med];
                samples.push(CausticSample {
                    s: s_acc + l,
                    pos: pos.to_array(),
                    wx,
                    wy,
                    w_major: wa,
                    w_minor: wb,
                    intensity_w_cm2: i_cm2,
                    n2: mm.mat.n2_m2_w.unwrap_or(0.0),
                    medium_element: mm.owner.and_then(|o| world.elem_of[o]).map(|i| world.elements[i].id.clone()),
                    medium: mm.mat.name.clone(),
                });
            }
            // waists inside this segment, per axis
            for (ax, name) in [(0usize, "x (horizontal)"), (1, "y (vertical)")] {
                let (sxx, sxu, suu) = (v[ax][ax], v[ax][ax + 2], v[ax + 2][ax + 2]);
                if suu <= 0.0 {
                    continue;
                }
                let lw = -n * sxu / suu;
                if lw > 1e-9 && lw < *len {
                    let s0 = (sxx - sxu * sxu / suu).max(0.0);
                    waists.push(Waist {
                        s: s_acc + lw,
                        pos: (*p0 + *d * lw).to_array(),
                        axis: name.into(),
                        w0_mm: 2.0 * s0.sqrt(),
                        rayleigh_mm: n * s0.sqrt() / suu.sqrt(),
                        medium: world.media[*med].mat.name.clone(),
                    });
                }
            }
            s_acc += len;
            if si > 0 {
                let st = &steps[si - 1];
                let (wx, wy, _, _) = widths(v);
                let sf = &world.surfaces[st.surf];
                let el = world.elements.iter().find(|e| e.surfaces.contains(&st.surf)).map(|e| e.id.clone()).unwrap_or_default();
                surfaces.push(SurfaceBeam {
                    s: s_acc - len,
                    surface: sf.name.clone(),
                    element_id: el,
                    wx,
                    wy,
                    branch: match st.branch {
                        Branch::Reflect => "reflected".into(),
                        Branch::Transmit => "transmitted".into(),
                        Branch::Order(m) => format!("diffraction order {m}"),
                        Branch::Pass => "pass".into(),
                    },
                    power_in: seg_t[si - 1],
                    v: *v,
                    pos: *p0,
                    dir: *d,
                    basis: basis(*d),
                    e: st.e,
                    medium: *med,
                });
            }
            path_points.push((*p0 + *d * *len).to_array());
        }
        if fail {
            terminated = format!("{terminated} (parabasal trace failed; caustic shown only up to first surface)");
        }
        let breakdown = best_i.map(|(imax, s_at, pos)| {
            let (mut likely, mut caution) = air_thresholds(src.emission.duration(), wl);
            if let Some(o) = bd_override {
                likely = o.likely_w_cm2;
                caution = o.caution_w_cm2;
            }
            let pcr = air_self_focusing_power(wl);
            let level = if imax >= likely { "likely" } else if imax >= caution { "caution" } else { "ok" };
            let mut note = String::from("Order-of-magnitude estimate for clean air; dust/aerosols lower ns-pulse thresholds substantially.");
            if p_peak > pcr {
                note = format!("Peak power {:.3e} W exceeds the critical power for self-focusing in air ({:.2e} W). {note}", p_peak, pcr);
            }
            BreakdownAssessment {
                peak_power_w: p_peak,
                max_intensity_w_cm2: imax,
                max_at_s: s_at,
                max_at_pos: pos.to_array(),
                likely_w_cm2: likely,
                caution_w_cm2: caution,
                level: level.into(),
                self_focusing_power_w: pcr,
                note,
            }
        });
        out.push(Caustic { source_id: src.id.clone(), wavelength_nm: wl * 1e3, samples, waists, surfaces, path_points, terminated_by: terminated, peak_power_w: p_peak, breakdown });
    }
    out
}
