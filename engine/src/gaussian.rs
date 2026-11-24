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

#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// Principal radii (major, minor) including transverse ray aberrations (aberrated
    /// caustics only), mm.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub w_aberrated: Option<[f64; 2]>,
    /// Peak intensity with aberrations (aberrated caustics only), W/cm².
    #[serde(skip_serializing_if = "Option::is_none")]
    pub intensity_aberrated_w_cm2: Option<f64>,
    /// Gaussian-weighted fraction of the beam that has passed every clear aperture so far
    /// (aberrated caustics only; the first-order beam is not clipped).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aperture_fraction: Option<f64>,
    /// Far-field 1/e² half-angle of the beam in this segment (rad).
    pub half_angle_rad: f64,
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
    /// Angle of incidence expressed in air, asin(n_in·sinθ_in) (deg; 90 if evanescent in air).
    pub aoi_air_deg: f64,
    /// Surface index in the world.
    #[serde(skip)]
    pub surf: usize,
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
    /// n_in·sinθ_in at the hit (sine of the equivalent angle in air)
    sin_air: f64,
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

/// What can happen to a beam at one interaction.
enum At {
    /// Possible continuations (branch, outgoing chief ray with `power` = fraction carried) and
    /// the index of the dominant one.
    Continue(Vec<(Branch, Ray)>, usize),
    /// The beam ends here; `push` = record a terminal step at the hit point.
    Stop { reason: String, push: bool },
}

fn interact(world: &World, chief: &Ray, surf: usize, p_local: Vec3) -> At {
    let s = &world.surfaces[surf];
    let n_w = s.frame.to_world_dir(s.shape.normal(p_local));
    match &s.kind {
        SurfKind::Interface { .. } => {
            let (sp, _) = interface_split(world, chief, surf, n_w);
            let pr = sp.r.as_ref().map_or(0.0, |r| r.power);
            let pt = sp.t.as_ref().map_or(0.0, |r| r.power);
            if pr <= 0.0 && pt <= 0.0 {
                return At::Stop { reason: format!("absorbed at {}", s.name), push: true };
            }
            let mut v = vec![];
            if let Some(t) = sp.t {
                v.push((Branch::Transmit, t));
            }
            if let Some(r) = sp.r {
                v.push((Branch::Reflect, r));
            }
            let dom = if pt >= pr { 0 } else { v.len() - 1 };
            At::Continue(v, dom)
        }
        SurfKind::Grating { lines_per_mm, reflective, eff, scale } => {
            let n = s.frame.rot.col(2);
            let o = grating_orders(world, chief, *lines_per_mm, *reflective, eff, *scale, n, s.frame.rot.col(0));
            let Some((dom, _)) = o.iter().enumerate().max_by(|a, b| a.1.1.total_cmp(&b.1.1)) else {
                return At::Stop { reason: format!("no propagating order at {}", s.name), push: false };
            };
            let v = o
                .iter()
                .map(|(dir, e, m)| {
                    let mut r = chief.clone();
                    r.dir = *dir;
                    r.power = *e;
                    (Branch::Order(*m), r)
                })
                .collect();
            At::Continue(v, dom)
        }
        SurfKind::Polarizer { axis_local, t_pass, t_block } => {
            let ax = s.frame.to_world_dir(*axis_local);
            let a = (ax - chief.dir * ax.dot(chief.dir)).normalize();
            let b = chief.dir.cross(a);
            let e2 = CVec3::real_times(a, chief.e.proj(a) * t_pass.sqrt()).add(&CVec3::real_times(b, chief.e.proj(b) * t_block.sqrt()));
            let mut r = chief.clone();
            r.power = e2.norm2();
            if r.power <= 0.0 {
                return At::Stop { reason: format!("blocked by {}", s.name), push: false };
            }
            r.e = e2.normalized();
            At::Continue(vec![(Branch::Pass, r)], 0)
        }
        SurfKind::Detector { transparent: true, .. } => At::Continue(vec![(Branch::Pass, chief.clone())], 0),
        SurfKind::Detector { .. } | SurfKind::Absorber => At::Stop { reason: format!("stopped at {}", s.name), push: true },
    }
}

fn launch_chief(src: &crate::build::SourceDef) -> Ray {
    let jones: [C64; 2] = src.jones.unwrap_or([c(1.0, 0.0), c(0.0, 0.0)]);
    let ex = src.frame.rot.col(0);
    let ey = src.frame.rot.col(1);
    Ray {
        pos: src.frame.origin,
        dir: src.frame.rot.col(2),
        wl: src.mean_wl_um,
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
    }
}

/// Chief-ray path of a laser source through the real geometry.
pub struct ChiefPath {
    steps: Vec<Step>,
    pub terminated: String,
    /// Free length after the last step (mm): to the blocking/next surface, or the escape length.
    tail_len: f64,
}

impl ChiefPath {
    pub fn branches(&self) -> Vec<Branch> {
        self.steps.iter().map(|s| s.branch).collect()
    }
    /// Short description of the path: its reflections and non-zero diffraction orders.
    pub fn describe(&self, world: &World) -> String {
        let parts: Vec<String> = self
            .steps
            .iter()
            .filter_map(|s| match s.branch {
                Branch::Reflect => Some(format!("{} (R)", world.surfaces[s.surf].name)),
                Branch::Order(m) if m != 0 => Some(format!("{} (order {m})", world.surfaces[s.surf].name)),
                _ => None,
            })
            .collect();
        if parts.is_empty() { "transmitted path".into() } else { parts.join(" → ") }
    }
    /// Fraction of the source power carried after the last step.
    pub fn power(&self) -> f64 {
        self.steps.last().map_or(1.0, |s| s.t)
    }
}

/// Trace the chief ray, following the dominant branch at each split (`fixed` = None) or the
/// given branch sequence (ghost paths; the path ends when the sequence is exhausted).
pub fn chief_path(world: &World, src_index: usize, fixed: Option<&[Branch]>, escape_len: f64) -> ChiefPath {
    let src = &world.sources[src_index];
    let wl = src.mean_wl_um;
    let mut chief = launch_chief(src);
    let mut steps: Vec<Step> = vec![];
    let mut terminated = "escaped".to_string();
    let mut tail_len = escape_len;
    let mut trans = 1.0;
    for _ in 0..256 {
        let Some(hit) = world.nearest(chief.pos, chief.dir) else { break };
        if fixed.is_some_and(|f| steps.len() >= f.len()) {
            terminated = "end of analysed ghost path".into();
            tail_len = hit.t;
            break;
        }
        trans *= (-world.media[chief.medium].mat.alpha_per_mm(wl) * hit.t).exp();
        if world.mesh_of_hit(hit.surf).is_some() {
            terminated = format!("blocked by {}", world.surface_name(hit.surf));
            tail_len = hit.t;
            break;
        }
        let s = &world.surfaces[hit.surf];
        let p = chief.pos + chief.dir * hit.t;
        if s.shape.is_conical() {
            terminated = format!("{} is conical (axicon): a Gaussian caustic is not defined beyond it — use the ray / wave detectors", s.name);
            steps.push(Step { surf: hit.surf, branch: Branch::Pass, pos: p, dir: chief.dir, medium: chief.medium, t: 0.0, e: chief.e, sin_air: f64::NAN });
            tail_len = 0.0;
            break;
        }
        chief.pos = p;
        let sin_air = {
            let n_w = s.frame.to_world_dir(s.shape.normal(hit.p_local));
            let ci = chief.dir.dot(n_w).abs().min(1.0);
            world.media[chief.medium].mat.index(wl).re * (1.0 - ci * ci).sqrt()
        };
        let (branch, next) = match interact(world, &chief, hit.surf, hit.p_local) {
            At::Stop { reason, push } => {
                terminated = reason;
                if push {
                    steps.push(Step { surf: hit.surf, branch: Branch::Pass, pos: p, dir: chief.dir, medium: chief.medium, t: 0.0, e: chief.e, sin_air: f64::NAN });
                    tail_len = 0.0;
                } else {
                    tail_len = hit.t;
                }
                break;
            }
            At::Continue(mut v, dom) => {
                let k = match fixed {
                    None => dom,
                    Some(f) => match v.iter().position(|(b, _)| *b == f[steps.len()]) {
                        Some(k) => k,
                        None => {
                            terminated = format!("ghost branch not available at {}", s.name);
                            tail_len = hit.t;
                            break;
                        }
                    },
                };
                v.swap_remove(k)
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
        steps.push(Step { surf: hit.surf, branch, pos: p, dir: chief.dir, medium: chief.medium, t: trans, e: chief.e, sin_air });
    }
    // a last segment that never reaches a surface escapes
    if terminated == "escaped" {
        tail_len = escape_len;
    }
    ChiefPath { steps, terminated, tail_len }
}

/// All beam paths of a laser source carrying at least `min_power` of the source power at their
/// end: branch sequences with their final power fraction (depth-first, at most `max_nodes`
/// interactions explored). A path ends where the beam stops, escapes or every continuation is
/// weaker than `min_power`.
pub fn enumerate_paths(world: &World, src_index: usize, min_power: f64, max_nodes: usize) -> (Vec<(Vec<Branch>, f64)>, bool) {
    struct E<'a> {
        world: &'a World,
        src_index: usize,
        min_power: f64,
        nodes: usize,
        max_nodes: usize,
        out: Vec<(Vec<Branch>, f64)>,
    }
    impl E<'_> {
        fn go(&mut self, mut chief: Ray, mut trans: f64, mut br: Vec<Branch>) {
            let w = self.world;
            loop {
                self.nodes += 1;
                if self.nodes > self.max_nodes || br.len() >= 256 {
                    break;
                }
                let Some(hit) = w.nearest(chief.pos, chief.dir) else { break };
                trans *= (-w.media[chief.medium].mat.alpha_per_mm(chief.wl) * hit.t).exp();
                if w.mesh_of_hit(hit.surf).is_some() {
                    break;
                }
                // terminal steps recorded by `chief_path` (conical surface, absorbing stop) are
                // part of the branch sequence, so that the dominant path compares equal
                if w.surfaces[hit.surf].shape.is_conical() {
                    br.push(Branch::Pass);
                    break;
                }
                let p = chief.pos + chief.dir * hit.t;
                chief.pos = p;
                let v = match interact(w, &chief, hit.surf, hit.p_local) {
                    At::Continue(v, _) => v,
                    At::Stop { push, .. } => {
                        if push {
                            br.push(Branch::Pass);
                        }
                        break;
                    }
                };
                let mut kids: Vec<(Branch, Ray, f64)> = vec![];
                for (b, mut r) in v {
                    let mut t = trans * r.power;
                    if let Some(m) = w.conversion_into(r.medium, chief.medium, self.src_index) {
                        t *= m.mean;
                    }
                    if t >= self.min_power {
                        r.pos = p;
                        r.power = 1.0;
                        kids.push((b, r, t));
                    }
                }
                let Some(last) = kids.pop() else { break };
                for (b, r, t) in kids {
                    let mut b2 = br.clone();
                    b2.push(b);
                    self.go(r, t, b2);
                }
                br.push(last.0);
                chief = last.1;
                trans = last.2;
            }
            self.out.push((br, trans));
        }
    }
    let src = &world.sources[src_index];
    let mut e = E { world, src_index, min_power, nodes: 0, max_nodes, out: vec![] };
    e.go(launch_chief(src), 1.0, vec![]);
    let truncated = e.nodes > max_nodes;
    (e.out, truncated)
}

pub fn caustics(world: &World, step_mm: f64, escape_len: f64, bd_override: Option<&BreakdownOverride>) -> Vec<Caustic> {
    (0..world.sources.len())
        .filter(|&i| matches!(world.sources[i].geom, SourceGeom::Laser { .. }))
        .map(|i| {
            let path = chief_path(world, i, None, escape_len);
            caustic_along(world, i, path, step_mm, escape_len, bd_override)
        })
        .collect()
}

/// Second-moment caustic of a laser source along a traced chief path.
/// Paraxial limit for the far-field 1/e² half-angle (rad) above which a focus is flagged as
/// non-paraxial (Gaussian description approximate at the few-% level).
pub const PARAXIAL_LIMIT_RAD: f64 = 0.2;

/// Second-moment caustic of a laser source along a traced chief path. With `aberrations`,
/// a real ray fan is traced through the same surfaces and the covariance of its transverse ray
/// aberrations (real minus first-order position) is added to the Gaussian second moments,
/// w² = w_G² + (2σ_ab)², giving `intensity_aberrated_w_cm2` (aberrated foci are larger).
pub fn caustic_along(world: &World, src_index: usize, path: ChiefPath, step_mm: f64, escape_len: f64, bd_override: Option<&BreakdownOverride>) -> Caustic {
    caustic_impl(world, src_index, path, step_mm, escape_len, bd_override, false)
}

pub fn caustic_along_aberrated(world: &World, src_index: usize, path: ChiefPath, step_mm: f64, escape_len: f64, bd_override: Option<&BreakdownOverride>) -> Caustic {
    caustic_impl(world, src_index, path, step_mm, escape_len, bd_override, true)
}

fn caustic_impl(world: &World, src_index: usize, path: ChiefPath, step_mm: f64, escape_len: f64, bd_override: Option<&BreakdownOverride>, aberrations: bool) -> Caustic {
    {
        let src = &world.sources[src_index];
        let SourceGeom::Laser { waist, waist_z, m2 } = &src.geom else { unreachable!("caustic of a non-laser source") };
        let wl = src.mean_wl_um;
        let n0 = world.media[AMBIENT].mat.index(wl).re;
        let lam0_mm = wl * 1e-3;
        let ex = src.frame.rot.col(0);
        let ey = src.frame.rot.col(1);
        let ChiefPath { steps, mut terminated, tail_len } = path;
        let _ = escape_len;

        // ---- parabasal rays: ray-transfer matrices to each step ----
        let (dp, du) = (1e-3, 1e-5);
        let z0 = src.frame.rot.col(2);
        let (b1, b2) = (ex, ey);
        let mut mats: Vec<M4> = vec![[[0.0; 4]; 4]; steps.len()];
        let mut fail = false;
        // a ray through the chief's surface sequence: (hit point, direction after) per step.
        // With `clip`, the trace stops (returns the steps reached so far) where the ray misses
        // a surface or lands outside its clear aperture; without, a miss returns None.
        let follow_c = |mut pos: Vec3, mut dir: Vec3, clip: bool| -> Option<Vec<(Vec3, Vec3)>> {
            let mut out = Vec::with_capacity(steps.len());
            let mut medium = AMBIENT;
            for st in &steps {
                let s = &world.surfaces[st.surf];
                let o = s.frame.to_local_point(pos);
                let d = s.frame.to_local_dir(dir);
                let mut ts = [0.0; 2];
                let n = s.shape.intersect(o, d, &mut ts);
                // choose the root closest to the chief's hit
                let cl = s.frame.to_local_point(st.pos);
                let best = ts[..n].iter().cloned().min_by(|a, b| ((o + d * *a) - cl).norm().total_cmp(&((o + d * *b) - cl).norm()));
                let Some(t) = best else {
                    return if clip { Some(out) } else { None };
                };
                let pl = o + d * t;
                if clip && !s.bound.contains(pl) {
                    return Some(out);
                }
                pos = s.frame.to_world_point(pl);
                let (nd, nm) = redirect(world, st.surf, (pos, dir), pl, medium, wl, st.branch);
                dir = nd;
                medium = nm;
                out.push((pos, dir));
            }
            Some(out)
        };
        let follow = |pos: Vec3, dir: Vec3| follow_c(pos, dir, false);
        // transverse (x, y, u, v) of a ray relative to the chief, on the plane ⟂ chief at step k
        let rel = |k: usize, pos: Vec3, dir: Vec3, l: f64| -> [f64; 4] {
            let st = &steps[k];
            let c = st.pos + st.dir * l;
            let n_med = world.media[st.medium].mat.index(wl).re;
            let tt = (c - pos).dot(st.dir) / dir.dot(st.dir);
            let q = pos + dir * tt;
            let (e1, e2) = basis(st.dir);
            let dz = dir.dot(st.dir);
            [(q - c).dot(e1), (q - c).dot(e2), n_med * dir.dot(e1) / dz, n_med * dir.dot(e2) / dz]
        };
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
                let Some(tr) = follow(pos, dir) else {
                    fail = true;
                    break;
                };
                for (k, (p, d)) in tr.iter().enumerate() {
                    let v = rel(k, *p, *d, 0.0);
                    for i in 0..4 {
                        mats[k][i][j] += sign * v[i] / (2.0 * h);
                    }
                }
            }
            if fail {
                break;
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

        // ---- real ray fan for transverse ray aberrations (geometric rays: Gaussian-weighted
        // positions over the beam, slopes from the wavefront curvature V_xu/V_xx) ----
        // each entry: (weight, source-local (x, y, u, v), trace)
        let mut fan: Vec<(f64, [f64; 4], Vec<(Vec3, Vec3)>)> = vec![];
        if aberrations && !fail && !steps.is_empty() {
            let mut sig = [0.0; 2];
            let mut curv = [0.0; 2];
            for a in 0..2 {
                let sx2 = (waist[a] / 2.0).powi(2);
                let su = m2[a] * lam0_mm / (2.0 * std::f64::consts::PI * waist[a]);
                let l = waist_z[a] / n0;
                let vxx = sx2 + l * l * su * su;
                sig[a] = vxx.sqrt();
                curv[a] = -l * su * su / vxx;
            }
            const NR: usize = 30;
            const NPHI: usize = 16;
            for i in 0..NR {
                let rho = (i as f64 + 0.5) * 0.1; // midpoint rule over ρ = r/σ ∈ [0, 3]
                let w = (-0.5 * rho * rho).exp() * rho;
                for jp in 0..NPHI {
                    let ph = 2.0 * std::f64::consts::PI * (jp as f64 + 0.5 * (i % 2) as f64) / NPHI as f64;
                    let (x, y) = (sig[0] * rho * ph.cos(), sig[1] * rho * ph.sin());
                    let inp = [x, y, curv[0] * x, curv[1] * y];
                    let pos = src.frame.origin + b1 * x + b2 * y;
                    let dir = (z0 + b1 * (inp[2] / n0) + b2 * (inp[3] / n0)).normalize();
                    // rays stop where they leave a clear aperture (trace shorter than `steps`)
                    if let Some(tr) = follow_c(pos, dir, true) {
                        fan.push((w, inp, tr));
                    }
                }
            }
        }
        let fan_w: f64 = fan.iter().map(|f| f.0).sum();
        // after step k, at distance l: (covariance [xx, xy, yy] of the ray aberrations of the
        // unclipped rays — None if fewer than 12 survive —, Gaussian-weighted fraction of the
        // fan that passed every clear aperture so far)
        let ab_cov = |k: usize, l: f64| -> Option<(Option<[f64; 3]>, f64)> {
            if fan.is_empty() {
                return None;
            }
            let n_med = world.media[steps[k].medium].mat.index(wl).re;
            let (mut sw, mut mx, mut my, mut sxx, mut sxy, mut syy, mut cnt) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0usize);
            for (w, inp, tr) in &fan {
                if tr.len() <= k {
                    continue; // clipped before this step
                }
                let (p, d) = tr[k];
                let r = rel(k, p, d, l);
                let m = &mats[k];
                let par: Vec<f64> = (0..4).map(|i| (0..4).map(|j| m[i][j] * inp[j]).sum()).collect();
                let dx = r[0] - (par[0] + l / n_med * par[2]);
                let dy = r[1] - (par[1] + l / n_med * par[3]);
                sw += w;
                mx += w * dx;
                my += w * dy;
                sxx += w * dx * dx;
                sxy += w * dx * dy;
                syy += w * dy * dy;
                cnt += 1;
            }
            let frac = sw / fan_w;
            if cnt < 12 {
                return Some((None, frac));
            }
            let (mx, my) = (mx / sw, my / sw);
            Some((Some([sxx / sw - mx * mx, sxy / sw - mx * my, syy / sw - my * my]), frac))
        };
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
        let first_len = steps.first().map_or(tail_len, |s| (s.pos - src.frame.origin).norm());
        segs.push((src.frame.origin, z0, first_len, v0, AMBIENT));
        if !fail {
            for (k, st) in steps.iter().enumerate() {
                let m = mmul(&mats[k], &r4t);
                let vk = mmul(&mmul(&m, &v0), &transpose(&m));
                let len = if k + 1 < steps.len() { (steps[k + 1].pos - st.pos).norm() } else { tail_len };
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
            ls.sort_by(|a, b| a.total_cmp(b));
            // far-field 1/e² half-angle of this segment (rad): 2σ_u / n
            let half_angle = 2.0 * v[2][2].max(v[3][3]).max(0.0).sqrt() / n;
            for l in ls {
                let vs = free(v, l / n);
                let (wx, wy, wa, wb) = widths(&vs);
                // peak of a Gaussian with these second-moment radii: 2P/(πw₁w₂); mm² → cm²
                let i_cm2 = 2.0 * p_peak * seg_t[si] / (std::f64::consts::PI * wa.max(1e-6) * wb.max(1e-6)) * 100.0;
                let (w_eff, i_ab, frac) = match (si, aberrations) {
                    (k1, true) if k1 >= 1 => match ab_cov(k1 - 1, l) {
                        Some((Some(c), frac)) => {
                            let mut ve = vs;
                            ve[0][0] += c[0];
                            ve[0][1] += c[1];
                            ve[1][0] += c[1];
                            ve[1][1] += c[2];
                            let (_, _, ea, eb) = widths(&ve);
                            (Some([ea, eb]), Some(frac * 2.0 * p_peak * seg_t[si] / (std::f64::consts::PI * ea.max(1e-6) * eb.max(1e-6)) * 100.0), Some(frac))
                        }
                        // almost everything clipped: scale the first-order estimate
                        Some((None, frac)) => (None, Some(frac * i_cm2), Some(frac)),
                        None => (None, None, None),
                    },
                    _ => (None, None, None),
                };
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
                    w_aberrated: w_eff,
                    intensity_aberrated_w_cm2: i_ab,
                    aperture_fraction: frac,
                    half_angle_rad: half_angle,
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
                    aoi_air_deg: st.sin_air.min(1.0).asin().to_degrees(),
                    surf: st.surf,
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
        Caustic { source_id: src.id.clone(), wavelength_nm: wl * 1e3, samples, waists, surfaces, path_points, terminated_by: terminated, peak_power_w: p_peak, breakdown }
    }
}
