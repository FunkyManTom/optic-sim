//! Non-sequential, polarisation-resolved, spectral ray tracer.
//!
//! Per interface the full complex Fresnel / thin-film coefficients are applied to the
//! s and p components of the ray's 3D field vector (polarisation ray tracing). Every watt
//! launched is accounted for: absorbed in an element (bulk, coating, absorber surfaces),
//! detected, escaped, or explicitly dropped by the power threshold / depth limit.

use crate::build::{AMBIENT, GratingEff, SurfKind, World};
use crate::math::{C64, CVec3, Rng, Vec3, c};
use crate::scene::{Scene, TraceMode};
use crate::source::{Ray, emit};
use rayon::prelude::*;
use std::f64::consts::PI;

pub const SPECTRUM_BINS: usize = 256;

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub t: f64,
    pub surf: usize,
    pub p_local: Vec3,
}

#[derive(Clone, Debug)]
pub struct DetAcc {
    pub grid: Vec<f64>,
    pub power: f64,
    pub hits: u64,
    /// Σp, Σpx, Σpy, Σpx², Σpy², Σpxy
    pub mom: [f64; 6],
    pub by_order: [f64; 4],
    pub spectrum: Vec<f64>,
    /// Power-weighted Stokes sums in the detector's (x, y) basis.
    pub stokes: [f64; 4],
    pub by_source: Vec<f64>,
}

#[derive(Clone, Debug)]
pub struct Segment {
    pub a: Vec3,
    pub b: Vec3,
    pub rel_power: f32,
    pub wl_nm: f32,
    pub source: u16,
    pub order: u8,
}

#[derive(Clone, Debug)]
pub struct Acc {
    pub absorbed: Vec<f64>, // by scene element index
    /// Heat deposited inside optics (bulk + coating absorption), excluding light stopped by
    /// absorber surfaces / mounts — the source term for thermal lensing.
    pub heat: Vec<f64>,
    /// Power removed from fundamentals by frequency conversion (W).
    pub converted: f64,
    /// Absorber-surface hit moments in element-local coords: Σp, Σpx, Σpy, Σpx², Σpy²
    pub abs_mom: Vec<[f64; 5]>,
    pub dets: Vec<DetAcc>,
    /// Wall strikes per beam tube (same order as `World::tubes`).
    pub tubes: Vec<TubeAcc>,
    pub escaped: f64,
    pub threshold: f64,
    /// Net power removed by Russian roulette (killed − boost); zero on average.
    pub roulette: f64,
    pub max_depth: f64,
    pub medium_mismatch: u64,
    pub rays: u64,
    pub segments_traced: u64,
    pub segs: Vec<Segment>,
    /// Bound on `segs` (memory): settings.max_display_segments.
    pub seg_cap: usize,
    pub launched: Vec<f64>,
}

/// Wall-loading map of a beam tube: bins in (arc length s, azimuth φ) holding Σ P/(r·stretch),
/// so that dividing by Δs·Δφ gives irradiance on the wall.
#[derive(Clone, Debug)]
pub struct TubeAcc {
    pub grid: Vec<f64>,
    /// Power per arc-length bin (W).
    pub line: Vec<f64>,
    pub ns: usize,
    pub bin_mm: f64,
    pub power: f64,
    pub s_range: [f64; 2],
}

pub const TUBE_PHI_BINS: usize = 144;

impl TubeAcc {
    pub fn new(length_mm: f64) -> TubeAcc {
        let bin_mm = (length_mm / 600.0).max(0.2);
        let ns = ((length_mm / bin_mm).ceil() as usize).max(1);
        TubeAcc { grid: vec![0.0; ns * TUBE_PHI_BINS], line: vec![0.0; ns], ns, bin_mm, power: 0.0, s_range: [f64::MAX, f64::MIN] }
    }
    pub fn add(&mut self, st: &[crate::tube::Piece], p_local: Vec3, power: f64) {
        let (s, phi, r, stretch) = crate::tube::locate(st, p_local);
        let i = ((s.max(0.0) / self.bin_mm) as usize).min(self.ns - 1);
        let j = ((phi / (2.0 * std::f64::consts::PI) * TUBE_PHI_BINS as f64) as usize).min(TUBE_PHI_BINS - 1);
        self.grid[i * TUBE_PHI_BINS + j] += power / (r.max(1e-9) * stretch);
        self.line[i] += power;
        self.power += power;
        let s = s.clamp(0.0, self.ns as f64 * self.bin_mm);
        self.s_range = [self.s_range[0].min(s), self.s_range[1].max(s)];
    }
}

impl Acc {
    pub fn new(n_elems: usize, world: &World, n_sources: usize) -> Acc {
        Acc {
            absorbed: vec![0.0; n_elems],
            heat: vec![0.0; n_elems],
            converted: 0.0,
            abs_mom: vec![[0.0; 5]; n_elems],
            dets: world
                .detectors
                .iter()
                .map(|d| DetAcc {
                    grid: vec![0.0; d.nx * d.ny],
                    power: 0.0,
                    hits: 0,
                    mom: [0.0; 6],
                    by_order: [0.0; 4],
                    spectrum: vec![0.0; SPECTRUM_BINS],
                    stokes: [0.0; 4],
                    by_source: vec![0.0; n_sources],
                })
                .collect(),
            tubes: world.tubes.iter().map(|t| TubeAcc::new(t.length_mm)).collect(),
            escaped: 0.0,
            threshold: 0.0,
            roulette: 0.0,
            max_depth: 0.0,
            medium_mismatch: 0,
            rays: 0,
            segments_traced: 0,
            segs: vec![],
            seg_cap: usize::MAX,
            launched: vec![0.0; n_sources],
        }
    }
    pub fn merge(mut self, o: Acc) -> Acc {
        let add = |a: &mut [f64], b: &[f64]| a.iter_mut().zip(b).for_each(|(x, y)| *x += y);
        add(&mut self.absorbed, &o.absorbed);
        add(&mut self.heat, &o.heat);
        self.converted += o.converted;
        for (a, b) in self.abs_mom.iter_mut().zip(&o.abs_mom) {
            add(a, b);
        }
        for (d, e) in self.dets.iter_mut().zip(&o.dets) {
            add(&mut d.grid, &e.grid);
            d.power += e.power;
            d.hits += e.hits;
            add(&mut d.mom, &e.mom);
            add(&mut d.by_order, &e.by_order);
            add(&mut d.spectrum, &e.spectrum);
            add(&mut d.stokes, &e.stokes);
            add(&mut d.by_source, &e.by_source);
        }
        for (a, b) in self.tubes.iter_mut().zip(&o.tubes) {
            add(&mut a.grid, &b.grid);
            add(&mut a.line, &b.line);
            a.power += b.power;
            a.s_range = [a.s_range[0].min(b.s_range[0]), a.s_range[1].max(b.s_range[1])];
        }
        self.escaped += o.escaped;
        self.threshold += o.threshold;
        self.roulette += o.roulette;
        self.max_depth += o.max_depth;
        self.medium_mismatch += o.medium_mismatch;
        self.rays += o.rays;
        self.segments_traced += o.segments_traced;
        add(&mut self.launched, &o.launched);
        self.seg_cap = self.seg_cap.min(o.seg_cap);
        self.segs.extend(o.segs);
        self.segs.truncate(self.seg_cap);
        self
    }
}

pub struct TraceCtx<'a> {
    pub world: &'a World,
    pub mode: TraceMode,
    pub min_rel: f64,
    pub roulette_rel: f64,
    pub max_depth: u32,
    pub wl_lo_um: f64,
    pub wl_hi_um: f64,
    pub escape_len: f64,
    /// Checked every few thousand segments inside a ray tree, so that a pathological tree
    /// (e.g. no power threshold in a resonator) cannot outlive the time limit.
    pub cancel: &'a (dyn Fn() -> bool + Sync),
    /// Display segments kept per accumulator (memory bound; results show at most this many).
    pub max_segs: usize,
}

impl World {
    /// Nearest valid intersection of the ray with any surface. Elements are culled with the
    /// bounding-volume hierarchy; equal distances resolve to the lower element index, exactly
    /// as a linear scan in element order would.
    pub fn nearest(&self, pos: Vec3, dir: Vec3) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        let mut best_t = f64::INFINITY;
        let mut best_el = usize::MAX;
        if self.bvh.nodes.is_empty() {
            for ei in 0..self.elements.len() {
                self.test_element(ei, pos, dir, &mut best, &mut best_t, &mut best_el);
            }
            return best;
        }
        let o = pos.to_array();
        let d = dir.to_array();
        let inv = [1.0 / d[0], 1.0 / d[1], 1.0 / d[2]];
        let nodes = &self.bvh.nodes;
        let Some(t_root) = crate::bvh::Bvh::enter(&nodes[0], o, inv) else { return None };
        let mut stack: [(u32, f64); 64] = [(0, 0.0); 64];
        stack[0] = (0, t_root);
        let mut sp = 1usize;
        while sp > 0 {
            sp -= 1;
            let (ni, t_in) = stack[sp];
            if t_in > best_t {
                continue;
            }
            let n = &nodes[ni as usize];
            if n.count > 0 {
                for &ei in &self.bvh.items[n.first as usize..(n.first + n.count) as usize] {
                    self.test_element(ei as usize, pos, dir, &mut best, &mut best_t, &mut best_el);
                }
                continue;
            }
            let (l, r) = (n.first, n.first + 1);
            let tl = crate::bvh::Bvh::enter(&nodes[l as usize], o, inv);
            let tr = crate::bvh::Bvh::enter(&nodes[r as usize], o, inv);
            // push the farther child first so the nearer one is visited next
            let mut push = |c: u32, t: Option<f64>| {
                if let Some(t) = t {
                    if t <= best_t && sp < stack.len() {
                        stack[sp] = (c, t);
                        sp += 1;
                    }
                }
            };
            match (tl, tr) {
                (Some(a), Some(b)) if a <= b => {
                    push(r, tr);
                    push(l, tl);
                }
                _ => {
                    push(l, tl);
                    push(r, tr);
                }
            }
        }
        best
    }

    #[inline]
    fn test_element(&self, ei: usize, pos: Vec3, dir: Vec3, best: &mut Option<Hit>, best_t: &mut f64, best_el: &mut usize) {
        let el = &self.elements[ei];
        // bounding-sphere rejection
        let oc = pos - el.center;
        let b = oc.dot(dir);
        let cc = oc.norm2() - el.radius * el.radius;
        if cc > 0.0 && b > 0.0 {
            return;
        }
        let disc = b * b - cc;
        if disc < 0.0 || (-b - disc.sqrt()) > *best_t {
            return;
        }
        // a lower element index wins a tie (linear-scan order)
        let better = |t: f64, best_t: f64, best_el: usize| t < best_t || (t == best_t && ei < best_el);
        let mut ts = [0.0; 2];
        for &mi in &el.meshes {
            let m = &self.meshes[mi];
            let o = m.frame.to_local_point(pos);
            let d = m.frame.to_local_dir(dir);
            let t_max = if ei < *best_el { best_t.next_up() } else { *best_t };
            if let Some((t, _)) = m.mesh.intersect(o, d, crate::geometry::T_MIN, t_max) {
                if better(t, *best_t, *best_el) {
                    *best_t = t;
                    *best_el = ei;
                    *best = Some(Hit { t, surf: self.surfaces.len() + mi, p_local: o + d * t });
                }
            }
        }
        for si in el.surfaces.clone() {
            let s = &self.surfaces[si];
            let o = s.frame.to_local_point(pos);
            let d = s.frame.to_local_dir(dir);
            let n = s.shape.intersect(o, d, &mut ts);
            for &t in &ts[..n] {
                if !better(t, *best_t, *best_el) {
                    break;
                }
                let p = o + d * t;
                if s.bound.contains(p) {
                    *best_t = t;
                    *best_el = ei;
                    *best = Some(Hit { t, surf: si, p_local: p });
                    break;
                }
            }
        }
    }
}

/// Transverse unit vectors (s, p_in) for incidence on a surface with unit normal `eta`
/// pointing into the incident medium.
#[inline]
fn s_basis(d: Vec3, eta: Vec3, e: &CVec3) -> Vec3 {
    let s = d.cross(eta);
    let n = s.norm();
    if n > 1e-9 {
        s / n
    } else {
        // normal incidence: any transverse direction (choose along the field's real part)
        let re = Vec3::new(e.x.re, e.y.re, e.z.re);
        let r = re - d * re.dot(d);
        if r.norm() > 1e-6 { r.normalize() } else { d.any_perp() }
    }
}

/// Result of an interface interaction: (reflected, transmitted) children with power, plus
/// absorbed power (coating / opaque exit medium).
pub struct Split {
    pub r: Option<Ray>,
    pub t: Option<Ray>,
    pub absorbed: f64,
}

/// Full polarisation-resolved Fresnel/TMM split at an interface surface.
pub fn interface_split(world: &World, ray: &Ray, si: usize, n_w: Vec3) -> (Split, bool) {
    let s = &world.surfaces[si];
    let SurfKind::Interface { m_neg, m_pos, coating } = &s.kind else { unreachable!() };
    let d = ray.dir;
    let cosd = d.dot(n_w);
    let from_neg = cosd > 0.0;
    let (m_in, m_out) = if from_neg { (*m_neg, *m_pos) } else { (*m_pos, *m_neg) };
    let mismatch = ray.medium != m_in;
    let eta = if from_neg { -n_w } else { n_w };
    let cos_i = cosd.abs().min(1.0);
    let n1 = world.media[m_in].mat.index(ray.wl);
    let n2 = world.media[m_out].mat.index(ray.wl);
    let f = coating.compute(n1, n2, cos_i, ray.wl, from_neg);

    let sv = s_basis(d, eta, &ray.e);
    let p_in = d.cross(sv);
    let es = ray.e.proj(sv);
    let ep = ray.e.proj(p_in);

    let d_r = (d + eta * (2.0 * cos_i)).normalize();
    let p_r = d_r.cross(sv);
    let e_r = CVec3::real_times(sv, f.rs * es).add(&CVec3::real_times(p_r, f.rp * ep));
    let pr = ray.power * e_r.norm2();

    // Refraction direction from the real parts of the indices (Snell's law).
    let mu = n1.re / n2.re;
    let k = 1.0 - mu * mu * (1.0 - cos_i * cos_i);
    let (mut pt, mut e_t, d_t) = if k > 0.0 && (f.big_ts > 0.0 || f.big_tp > 0.0) {
        let d_t = (d * mu + eta * (mu * cos_i - k.sqrt())).normalize();
        let p_t = d_t.cross(sv);
        let ts = if f.ts.norm_sqr() > 0.0 { f.ts * (f.big_ts / f.ts.norm_sqr()).sqrt() } else { c(0.0, 0.0) };
        let tp = if f.tp.norm_sqr() > 0.0 { f.tp * (f.big_tp / f.tp.norm_sqr()).sqrt() } else { c(0.0, 0.0) };
        let e_t = CVec3::real_times(sv, ts * es).add(&CVec3::real_times(p_t, tp * ep));
        (ray.power * e_t.norm2(), e_t, d_t)
    } else {
        (0.0, CVec3::default(), d)
    };
    let mut absorbed = (ray.power - pr - pt).max(0.0);
    if pt > 0.0 && world.media[m_out].mat.is_opaque(ray.wl) {
        absorbed += pt;
        pt = 0.0;
        e_t = CVec3::default();
    }
    let child = |dir: Vec3, e: CVec3, power: f64, medium: usize| Ray {
        pos: ray.pos,
        dir,
        wl: ray.wl,
        e: e.normalized(),
        power,
        launch_power: ray.launch_power,
        opl: ray.opl,
        medium,
        depth: ray.depth + 1,
        order: ray.order,
        source: ray.source,
        record: ray.record,
        kvec: None,
    };
    let mut r = if pr > 0.0 { Some(child(d_r, e_r, pr, m_in)) } else { None };
    let mut t = if pt > 0.0 { Some(child(d_t, e_t, pt, m_out)) } else { None };
    // The weaker branch becomes a higher-order (ghost) path.
    if let (Some(rr), Some(tt)) = (&mut r, &mut t) {
        if rr.power < tt.power {
            rr.order = rr.order.saturating_add(1);
        } else {
            tt.order = tt.order.saturating_add(1);
        }
    }
    (Split { r, t, absorbed }, mismatch)
}

/// Integer-order Bessel function J_m(x) via its periodic integral representation
/// (trapezoidal rule converges spectrally for periodic integrands).
pub fn bessel_j(m: i32, x: f64) -> f64 {
    let n = 256;
    let mut s = 0.0;
    for k in 0..n {
        let tau = PI * (k as f64 + 0.5) / n as f64;
        s += (m as f64 * tau - x * tau.sin()).cos();
    }
    s / n as f64
}

/// J_0(x) … J_mmax(x) at once by Miller's backward recurrence, normalised with
/// J_0 + 2 Σ J_2k = 1 (accurate to ~1e-15; replaces mmax+1 quadratures on the hot path).
pub fn bessel_j_all(mmax: usize, x: f64) -> Vec<f64> {
    let mut out = vec![0.0; mmax + 1];
    if x == 0.0 {
        out[0] = 1.0;
        return out;
    }
    let ax = x.abs();
    let mut start = mmax.max(ax as usize) + 20 + (ax.sqrt() * 10.0) as usize;
    start += start % 2; // even
    let (mut fp, mut f) = (0.0f64, 1e-30f64); // f_{k+1}, f_k
    let mut norm = 0.0;
    for k in (0..=start).rev() {
        if k <= mmax {
            out[k] = f;
        }
        if k % 2 == 0 {
            norm += if k == 0 { f } else { 2.0 * f };
        }
        if k == 0 {
            break;
        }
        let fm = 2.0 * k as f64 / ax * f - fp; // f_{k−1}
        fp = f;
        f = fm;
        if f.abs() > 1e250 {
            // rescale to avoid overflow
            out.iter_mut().for_each(|v| *v *= 1e-250);
            norm *= 1e-250;
            fp *= 1e-250;
            f *= 1e-250;
        }
    }
    for (m, v) in out.iter_mut().enumerate() {
        *v /= norm;
        if x < 0.0 && m % 2 == 1 {
            *v = -*v;
        }
    }
    out
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 { 1.0 } else { (PI * x).sin() / (PI * x) }
}

/// Diffraction orders leaving a grating: (direction, absolute efficiency) pairs.
pub fn grating_orders(world: &World, ray: &Ray, lines_per_mm: f64, reflective: bool, eff: &GratingEff, scale: f64, frame_rot_n: Vec3, g_dir: Vec3) -> Vec<(Vec3, f64, i32)> {
    let d = ray.dir;
    let n = frame_rot_n;
    let n_amb = world.media[AMBIENT].mat.index(ray.wl).re;
    let cos_i = d.dot(n).abs();
    let kt = d - n * d.dot(n);
    let lam_mm = ray.wl * 1e-3;
    let side = if d.dot(n) > 0.0 { 1.0 } else { -1.0 };
    let (orders, absolute): (Vec<(i32, f64)>, bool) = match eff {
        GratingEff::Table(o) => (o.clone(), true),
        GratingEff::Sinusoidal { depth_um, max_order, n_sub } => {
            let phi = if reflective { 2.0 * PI * depth_um * cos_i / ray.wl } else { PI * (n_sub.index(ray.wl).re - 1.0) * depth_um / ray.wl };
            let j = bessel_j_all(max_order.unsigned_abs() as usize, phi);
            ((-max_order..=*max_order).map(|m| (m, j[m.unsigned_abs() as usize].powi(2))).collect(), false)
        }
        GratingEff::Blazed { blaze_um, max_order } => ((-max_order..=*max_order).map(|m| (m, sinc(m as f64 - blaze_um / ray.wl).powi(2))).collect(), false),
    };
    let mut out = vec![];
    for (m, e) in orders {
        let kt2 = kt + g_dir * (m as f64 * lam_mm * lines_per_mm / n_amb);
        let s2 = kt2.norm2();
        if s2 >= 1.0 || e <= 0.0 {
            continue; // evanescent
        }
        let cn = (1.0 - s2).sqrt();
        let dir = if reflective { kt2 - n * (side * cn) } else { kt2 + n * (side * cn) };
        out.push((dir.normalize(), e, m));
    }
    if !absolute {
        let tot: f64 = out.iter().map(|o| o.1).sum();
        if tot > 0.0 {
            out.iter_mut().for_each(|o| o.1 /= tot);
        }
    }
    out.iter_mut().for_each(|o| o.1 *= scale);
    out
}

impl<'a> TraceCtx<'a> {
    fn record_segment(&self, acc: &mut Acc, ray: &Ray, b: Vec3) {
        acc.segments_traced += 1;
        if ray.record && acc.segs.len() < self.max_segs.min(acc.seg_cap) {
            acc.segs.push(Segment {
                a: ray.pos,
                b,
                rel_power: if ray.launch_power > 0.0 { (ray.power / ray.launch_power) as f32 } else { 0.0 },
                wl_nm: (ray.wl * 1e3) as f32,
                source: ray.source,
                order: ray.order,
            });
        }
    }

    fn detect(&self, acc: &mut Acc, ray: &Ray, det: usize, p_local: Vec3) {
        let dd = &self.world.detectors[det];
        let a = &mut acc.dets[det];
        let p = ray.power;
        let (x, y) = (p_local.x, p_local.y);
        let ix = (((x / dd.width) + 0.5) * dd.nx as f64).floor() as isize;
        let iy = (((y / dd.height) + 0.5) * dd.ny as f64).floor() as isize;
        if ix >= 0 && iy >= 0 && (ix as usize) < dd.nx && (iy as usize) < dd.ny {
            a.grid[iy as usize * dd.nx + ix as usize] += p;
        }
        a.power += p;
        a.hits += 1;
        a.mom[0] += p;
        a.mom[1] += p * x;
        a.mom[2] += p * y;
        a.mom[3] += p * x * x;
        a.mom[4] += p * y * y;
        a.mom[5] += p * x * y;
        a.by_order[(ray.order as usize).min(3)] += p;
        a.by_source[ray.source as usize] += p;
        let fb = (ray.wl - self.wl_lo_um) / (self.wl_hi_um - self.wl_lo_um);
        let b = ((fb * SPECTRUM_BINS as f64) as isize).clamp(0, SPECTRUM_BINS as isize - 1) as usize;
        a.spectrum[b] += p;
        let ex = dd.frame.rot.col(0);
        let ey = dd.frame.rot.col(1);
        let (fx, fy) = (ray.e.proj(ex), ray.e.proj(ey));
        let n = (fx.norm_sqr() + fy.norm_sqr()).max(1e-300);
        let cross = fx * fy.conj();
        a.stokes[0] += p;
        a.stokes[1] += p * (fx.norm_sqr() - fy.norm_sqr()) / n;
        a.stokes[2] += p * 2.0 * cross.re / n;
        a.stokes[3] += p * 2.0 * cross.im / n;
    }

    fn push(&self, stack: &mut Vec<Ray>, acc: &mut Acc, rng: &mut Rng, mut r: Ray) {
        if r.power < self.min_rel * r.launch_power {
            acc.threshold += r.power;
            return;
        }
        let cut = self.roulette_rel * r.launch_power;
        if matches!(self.mode, TraceMode::Split) && r.power < cut {
            // Russian roulette: survive with probability P/cut carrying `cut` (unbiased)
            if rng.uniform() * cut < r.power {
                acc.roulette += r.power - cut;
                r.power = cut;
            } else {
                acc.roulette += r.power;
                return;
            }
        }
        stack.push(r);
    }

    /// Trace one launched ray and all of its descendants.
    pub fn trace(&self, root: Ray, acc: &mut Acc, rng: &mut Rng, stack: &mut Vec<Ray>) {
        let w = self.world;
        stack.clear();
        stack.push(root);
        let mut n = 0u32;
        while let Some(mut ray) = stack.pop() {
            n = n.wrapping_add(1);
            if n % 8192 == 0 && (self.cancel)() {
                stack.clear();
                return;
            }
            acc.rays += 1;
            if ray.depth > self.max_depth {
                acc.max_depth += ray.power;
                continue;
            }
            let Some(hit) = w.nearest(ray.pos, ray.dir) else {
                let end = ray.pos + ray.dir * self.escape_len;
                self.record_segment(acc, &ray, end);
                if ray.medium == AMBIENT {
                    acc.escaped += ray.power;
                } else {
                    // Inside a solid with no exit surface: geometry leak. Count as escaped.
                    acc.escaped += ray.power;
                    acc.medium_mismatch += 1;
                }
                continue;
            };
            let p_world = ray.pos + ray.dir * hit.t;
            if let Some(m) = w.mesh_of_hit(hit.surf) {
                // mechanical part: perfect absorber (bulk attenuation up to it first)
                self.record_segment(acc, &ray, p_world);
                let med = &w.media[ray.medium];
                let keep = (-med.mat.alpha_per_mm(ray.wl) * hit.t).exp();
                if let Some(o) = med.owner {
                    acc.absorbed[o] += ray.power * (1.0 - keep);
                }
                ray.power *= keep;
                acc.absorbed[m.elem] += ray.power;
                if let Some(ti) = w.tubes.iter().position(|t| t.scene_index == m.elem) {
                    acc.tubes[ti].add(&w.tubes[ti].pieces, m.frame.to_local_point(p_world), ray.power);
                }
                continue;
            }
            let surf = &w.surfaces[hit.surf];
            self.record_segment(acc, &ray, p_world);

            // Bulk propagation through the current medium.
            let med = &w.media[ray.medium];
            let alpha = med.mat.alpha_per_mm(ray.wl);
            if alpha > 0.0 {
                let keep = (-alpha * hit.t).exp();
                let lost = ray.power * (1.0 - keep);
                if let Some(o) = med.owner {
                    acc.absorbed[o] += lost;
                    acc.heat[o] += lost;
                }
                ray.power *= keep;
            }
            if let (Some(ax), Some(ne), false) = (med.optic_axis, med.mat.index_e(ray.wl), med.double_refraction) {
                ray.e = birefringent_retard(&ray.e, ray.dir, ax, med.mat.index(ray.wl).re, ne.re, ray.wl, hit.t);
            }
            // e-rays advance their phase by k·s per unit ray length
            ray.opl += match ray.kvec {
                Some(k) => k.dot(ray.dir),
                None => med.mat.index(ray.wl).re,
            } * hit.t;
            ray.pos = p_world;

            let n_w = surf.frame.to_world_dir(surf.shape.normal(hit.p_local));
            match &surf.kind {
                SurfKind::Absorber => {
                    acc.absorbed[surf.elem] += ray.power;
                    if let Some(el) = w.elem_of[surf.elem].map(|i| &w.elements[i]) {
                        let q = el.frame.to_local_point(p_world);
                        let m = &mut acc.abs_mom[surf.elem];
                        let p = ray.power;
                        m[0] += p;
                        m[1] += p * q.x;
                        m[2] += p * q.y;
                        m[3] += p * q.x * q.x;
                        m[4] += p * q.y * q.y;
                    }
                }
                SurfKind::Detector { det, transparent } => {
                    self.detect(acc, &ray, *det, hit.p_local);
                    if *transparent {
                        stack.push(ray);
                    }
                }
                SurfKind::Polarizer { axis_local, t_pass, t_block } => {
                    let ax = surf.frame.to_world_dir(*axis_local);
                    let a = (ax - ray.dir * ax.dot(ray.dir)).normalize();
                    let b = ray.dir.cross(a);
                    let (ea, eb) = (ray.e.proj(a), ray.e.proj(b));
                    let e2 = CVec3::real_times(a, ea * t_pass.sqrt()).add(&CVec3::real_times(b, eb * t_block.sqrt()));
                    let pt = ray.power * e2.norm2();
                    acc.absorbed[surf.elem] += ray.power - pt;
                    let mut r = ray;
                    r.power = pt;
                    r.e = e2.normalized();
                    r.depth += 1;
                    if pt > 0.0 {
                        self.push(stack, acc, rng, r);
                    }
                }
                SurfKind::Grating { lines_per_mm, reflective, eff, scale } => {
                    let n = surf.frame.rot.col(2);
                    if ray.dir.dot(n) <= 0.0 {
                        acc.absorbed[surf.elem] += ray.power; // back side
                        continue;
                    }
                    let g = surf.frame.rot.col(0);
                    let orders = grating_orders(w, &ray, *lines_per_mm, *reflective, eff, *scale, n, g);
                    let tot: f64 = orders.iter().map(|o| o.1).sum();
                    acc.absorbed[surf.elem] += ray.power * (1.0 - tot).max(0.0);
                    let strongest = orders.iter().map(|o| o.1).fold(0.0, f64::max);
                    let mk = |dir: Vec3, p: f64, e: f64| {
                        let mut r = ray.clone();
                        r.dir = dir;
                        r.power = p;
                        let ev = r.e.add(&CVec3::real_times(dir, -r.e.proj(dir)));
                        r.e = ev.normalized();
                        r.depth += 1;
                        if e < strongest {
                            r.order = r.order.saturating_add(1);
                        }
                        r
                    };
                    match self.mode {
                        TraceMode::Split => {
                            for (dir, e, _) in &orders {
                                let r = mk(*dir, ray.power * e, *e);
                                self.push(stack, acc, rng, r);
                            }
                        }
                        TraceMode::MonteCarlo => {
                            let mut u = rng.uniform();
                            let mut chosen = None;
                            for (dir, e, _) in &orders {
                                if u < *e {
                                    chosen = Some((*dir, *e));
                                    break;
                                }
                                u -= e;
                            }
                            // Absorbed share has already been booked in expectation; re-weight.
                            acc.absorbed[surf.elem] -= ray.power * (1.0 - tot).max(0.0);
                            match chosen {
                                Some((dir, e)) => {
                                    let r = mk(dir, ray.power, e);
                                    self.push(stack, acc, rng, r);
                                }
                                None => acc.absorbed[surf.elem] += ray.power,
                            }
                        }
                    }
                }
                SurfKind::Interface { .. } => {
                    let (kids, absorbed, mismatch) = crate::biref::interface_children(w, &ray, hit.surf, n_w);
                    if mismatch {
                        acc.medium_mismatch += 1;
                    }
                    // frequency conversion: a fundamental entering a converting crystal is depleted
                    let deplete = |k: &mut crate::source::Ray, acc: &mut Acc| {
                        if let Some(map) = w.conversion_into(k.medium, ray.medium, k.source as usize) {
                            let f = map.at(p_world);
                            acc.converted += k.power * (1.0 - f);
                            k.power *= f;
                        }
                    };
                    match self.mode {
                        TraceMode::Split => {
                            acc.absorbed[surf.elem] += absorbed;
                            acc.heat[surf.elem] += absorbed;
                            for mut k in kids {
                                deplete(&mut k, acc);
                                if k.power > 0.0 {
                                    self.push(stack, acc, rng, k);
                                }
                            }
                        }
                        TraceMode::MonteCarlo => {
                            let tot: f64 = kids.iter().map(|k| k.power).sum();
                            let mut u = rng.uniform() * ray.power;
                            let mut pick = None;
                            for k in kids {
                                if u < k.power {
                                    pick = Some(k);
                                    break;
                                }
                                u -= k.power;
                            }
                            match pick {
                                Some(mut r) => {
                                    r.power = ray.power;
                                    deplete(&mut r, acc);
                                    self.push(stack, acc, rng, r);
                                }
                                None => {
                                    // coating / opaque-exit absorption: also a heat source
                                    let _ = tot;
                                    acc.absorbed[surf.elem] += ray.power;
                                    acc.heat[surf.elem] += ray.power;
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Retardation in a uniaxial medium over geometric length `len` (mm): the field is split
/// into ordinary (⟂ optic axis) and extraordinary components; the latter sees
/// n_e(θ) = (cos²θ/n_o² + sin²θ/n_e²)^{-1/2}, θ = angle between wave vector and optic axis.
/// (Walk-off of the extraordinary ray is neglected: the ray is not laterally split.)
pub fn birefringent_retard(e: &CVec3, d: Vec3, axis: Vec3, no: f64, ne: f64, wl_um: f64, len: f64) -> CVec3 {
    let o = d.cross(axis);
    if o.norm() < 1e-12 {
        return *e;
    }
    let o = o.normalize();
    let ev = o.cross(d);
    let ct = d.dot(axis);
    let st2 = 1.0 - ct * ct;
    let n_eff = 1.0 / (ct * ct / (no * no) + st2 / (ne * ne)).sqrt();
    let k0 = 2.0 * PI / (wl_um * 1e-3);
    let dphi = k0 * (n_eff - no) * len;
    let eo = e.proj(o);
    let ee = e.proj(ev);
    let ph: C64 = c(dphi.cos(), dphi.sin());
    CVec3::real_times(o, eo).add(&CVec3::real_times(ev, ee * ph))
}

/// Launch all sources and trace in parallel.
pub fn run(world: &World, scene: &Scene) -> Acc {
    run_cancellable(world, scene, &|| false)
}

/// Like `run`, but stops launching new ray chunks once `cancel()` returns true.
pub fn run_cancellable(world: &World, scene: &Scene, cancel: &(dyn Fn() -> bool + Sync)) -> Acc {
    let st = &scene.settings;
    let n_elems = scene.elements.len();
    let n_sources = world.sources.len();
    let (mut lo, mut hi) = (f64::MAX, f64::MIN);
    // spectral range of all sources (incl. beams generated by frequency conversion)
    for src in &world.sources {
        let (a, b) = src.spectrum.range_nm();
        lo = lo.min(a);
        hi = hi.max(b);
    }
    if lo >= hi {
        lo = 400.0;
        hi = 700.0;
    }
    let extent = world.elements.iter().map(|e| e.center.norm() + e.radius).fold(100.0, f64::max);
    let ctx = TraceCtx {
        world,
        mode: st.mode.clone(),
        min_rel: st.min_relative_power,
        roulette_rel: st.roulette_relative_power,
        max_depth: st.max_depth,
        wl_lo_um: lo * 1e-3,
        wl_hi_um: hi * 1e-3,
        escape_len: (0.25 * extent).max(50.0),
        cancel,
        max_segs: st.max_display_segments,
    };
    const CHUNK: usize = 2048;
    let jobs: Vec<(usize, usize)> = world
        .sources
        .iter()
        .enumerate()
        .flat_map(|(si, s)| (0..s.rays.div_ceil(CHUNK)).map(move |c| (si, c)))
        .collect();
    jobs.par_iter()
        .fold(
            || Acc { seg_cap: st.max_display_segments, ..Acc::new(n_elems, world, n_sources) },
            |mut acc, &(si, chunk)| {
                if cancel() {
                    return acc;
                }
                let src = &world.sources[si];
                let mut rng = Rng::new(st.seed, ((si as u64) << 32) | chunk as u64);
                let mut buf = Vec::with_capacity(2);
                let mut stack = Vec::with_capacity(64);
                let start = chunk * CHUNK;
                let end = ((chunk + 1) * CHUNK).min(src.rays);
                for i in start..end {
                    buf.clear();
                    let n_amb = world.media[AMBIENT].mat.index(src.mean_wl_um).re;
                    emit(src, si as u16, i, src.rays, n_amb, &mut rng, i < st.record_rays, &mut buf);
                    for r in buf.drain(..) {
                        acc.launched[si] += r.power;
                        ctx.trace(r, &mut acc, &mut rng, &mut stack);
                    }
                }
                acc
            },
        )
        .reduce(|| Acc { seg_cap: st.max_display_segments, ..Acc::new(n_elems, world, n_sources) }, |a, b| a.merge(b))
}

#[cfg(test)]
mod bessel_tests {
    #[test]
    fn miller_matches_quadrature() {
        for &x in &[1e-6, 0.3, 1.0, 2.1, 5.0, 12.5, 30.0, -3.7] {
            let all = super::bessel_j_all(12, x);
            for m in 0..=12 {
                let q = super::bessel_j(m as i32, x);
                assert!((all[m] - q).abs() < 1e-12, "J_{m}({x}): {} vs {}", all[m], q);
            }
        }
    }
}
