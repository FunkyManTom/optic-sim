//! Physical-optics (wave) propagation: coherent interference and hard-edge diffraction.
//!
//! For every laser source the ray tracer's chief-ray tree is expanded into all beam paths
//! (reflection/transmission branches, diffraction orders) that carry more than a threshold
//! power and reach a detector. Along each path a sampled complex vector field (two transverse
//! components) is propagated:
//!
//! * Free space: scalar diffraction with a Gaussian "pilot beam" that selects, per axis,
//!   plane-to-plane angular-spectrum propagation inside the Rayleigh range and single-FFT
//!   Fresnel transforms (waist ↔ spherical reference) outside it — the classic physical-optics
//!   propagation scheme (Lawrence, Appl. Opt. & Opt. Eng. 1992; as used in Zemax POP). The
//!   angular spectrum is evaluated exactly (non-paraxially) when both axes are in the near zone.
//! * Optical elements: every grid sample launches a ray along the local wavefront normal
//!   (from the field's phase gradient) through the exact 3D surfaces of the element, with
//!   polarisation-resolved Fresnel/thin-film coefficients, bulk absorption, birefringent
//!   retardance and grating phases. Phase is transported by the optical path length
//!   (Malus–Dupin), amplitude by energy conservation in the ray tube; the result is
//!   resampled on the output grid by triangle rasterisation. Edges and mounts clip the field.
//! * Apertures (irises, slits, blades): hard-edge masks; small openings are re-gridded so the
//!   opening is resolved, then diffraction emerges from the subsequent propagation.
//! * Detectors: fields of all paths are summed coherently as 3D complex vectors.
//!   Temporal coherence: incoherent average over wavelength samples drawn by quantiles of the
//!   emission spectrum (fringe visibility vs path difference follows the spectrum's Fourier
//!   transform). Partial spatial coherence (M² > 1): a Gaussian-Schell-model beam is exactly an
//!   incoherent superposition of coherent Gaussians with Gaussian-distributed tilt; it is
//!   sampled by random tilt realisations.

use crate::build::{AMBIENT, ElemInfo, SourceGeom, SourceDef, SurfKind, World};
use crate::geometry::{Bound, Shape, T_MIN};
use crate::gaussian::basis;
use crate::math::{C64, CVec3, Rng, Vec3, c};
use crate::scene::{Scene, WaveSettings};
use crate::source::Ray;
use crate::spectrum::Spectrum;
use crate::trace::{birefringent_retard, grating_orders, interface_split};
use rayon::prelude::*;
use rustfft::{Fft, FftPlanner};
use serde::Serialize;
use std::f64::consts::PI;
use std::sync::Arc;
use std::time::Instant;

// ------------------------------------------------------------------------------------------
// Path description
// ------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Br {
    R,
    T,
    Order(i32),
    Pass,
}

#[derive(Clone, Debug, PartialEq)]
enum PStep {
    /// Consecutive interactions with one element.
    Element { elem: usize, hits: Vec<(usize, Br)>, entry: Vec3, d_in: Vec3, exit: Vec3, d_out: Vec3, delta_in: f64 },
    Aperture { surf: usize, at: Vec3 },
    Probe { det: usize, at: Vec3 },
    Detector { det: usize, at: Vec3 },
}

#[derive(Clone, Debug)]
struct Path {
    steps: Vec<PStep>,
    power: f64,
    opl_at_det: Vec<(usize, f64)>,
    descr: String,
}

#[derive(Clone, Debug)]
enum Raw {
    Hit { surf: usize, elem: usize, br: Br, at: Vec3, d_in: Vec3, d_out: Vec3 },
    Aperture { surf: usize, at: Vec3 },
    Probe { det: usize, at: Vec3 },
    Detector { det: usize, at: Vec3 },
}

/// Aperture planes the segment [a, a + d·len] passes through (inside their opening).
fn aperture_crossings(world: &World, a: Vec3, d: Vec3, len: f64) -> Vec<(f64, usize, Vec3)> {
    let mut v = vec![];
    for (si, s) in world.surfaces.iter().enumerate() {
        if !matches!(s.kind, SurfKind::Absorber) || !matches!(s.shape, Shape::Plane) {
            continue;
        }
        let Bound::Ring { outer, hole } = &s.bound else { continue };
        let o = s.frame.to_local_point(a);
        let dl = s.frame.to_local_dir(d);
        if dl.z.abs() < 1e-12 {
            continue;
        }
        let t = -o.z / dl.z;
        if t <= T_MIN || t >= len {
            continue;
        }
        let p = o + dl * t;
        if outer.contains(p) && hole.contains(p) {
            v.push((t, si, a + d * t));
        }
    }
    v.sort_by(|x, y| x.0.total_cmp(&y.0));
    v
}

struct Explorer<'a> {
    world: &'a World,
    min_power: f64,
    paths: Vec<(Vec<Raw>, f64, Vec<(usize, f64)>)>,
    nodes: usize,
    escape_len: f64,
}

impl<'a> Explorer<'a> {
    fn explore(&mut self, mut ray: Ray, mut raw: Vec<Raw>, mut opls: Vec<(usize, f64)>) {
        let w = self.world;
        for _ in 0..64 {
            self.nodes += 1;
            if self.nodes > 20000 {
                return;
            }
            let hit = w.nearest(ray.pos, ray.dir);
            let seg_len = hit.map_or(self.escape_len, |h| h.t);
            if ray.medium == AMBIENT {
                for (t, si, at) in aperture_crossings(w, ray.pos, ray.dir, seg_len) {
                    let _ = t;
                    raw.push(Raw::Aperture { surf: si, at });
                }
            }
            let Some(hit) = hit else { break };
            if w.mesh_of_hit(hit.surf).is_some() {
                break;
            }
            let s = &w.surfaces[hit.surf];
            let p = ray.pos + ray.dir * hit.t;
            ray.opl += w.media[ray.medium].mat.index(ray.wl).re * hit.t;
            ray.power *= (-w.media[ray.medium].mat.alpha_per_mm(ray.wl) * hit.t).exp();
            ray.pos = p;
            let n_w = s.frame.to_world_dir(s.shape.normal(hit.p_local));
            match &s.kind {
                SurfKind::Interface { .. } => {
                    let (sp, _) = interface_split(w, &ray, hit.surf, n_w);
                    let mut kids: Vec<(Ray, Br)> = vec![];
                    if let Some(r) = sp.r {
                        kids.push((r, Br::R));
                    }
                    if let Some(t) = sp.t {
                        kids.push((t, Br::T));
                    }
                    let kids: Vec<(Ray, Br)> = kids.into_iter().filter(|k| k.0.power >= self.min_power).collect();
                    if kids.is_empty() {
                        break;
                    }
                    let n = kids.len();
                    for (i, (mut k, br)) in kids.into_iter().enumerate() {
                        k.pos = p;
                        let mut r2 = raw.clone();
                        r2.push(Raw::Hit { surf: hit.surf, elem: s.elem, br, at: p, d_in: ray.dir, d_out: k.dir });
                        if i + 1 < n {
                            self.explore(k, r2, opls.clone());
                        } else {
                            raw = r2;
                            ray = k;
                        }
                    }
                    continue;
                }
                SurfKind::Grating { lines_per_mm, reflective, eff, scale } => {
                    let o = grating_orders(w, &ray, *lines_per_mm, *reflective, eff, *scale, s.frame.rot.col(2), s.frame.rot.col(0));
                    let kids: Vec<_> = o.into_iter().filter(|x| x.1 * ray.power >= self.min_power).collect();
                    if kids.is_empty() || ray.dir.dot(s.frame.rot.col(2)) <= 0.0 {
                        break;
                    }
                    let n = kids.len();
                    for (i, (dir, e, m)) in kids.into_iter().enumerate() {
                        let mut k = ray.clone();
                        k.dir = dir;
                        k.power *= e;
                        let mut r2 = raw.clone();
                        r2.push(Raw::Hit { surf: hit.surf, elem: s.elem, br: Br::Order(m), at: p, d_in: ray.dir, d_out: dir });
                        if i + 1 < n {
                            self.explore(k, r2, opls.clone());
                        } else {
                            raw = r2;
                            ray = k;
                        }
                    }
                    continue;
                }
                SurfKind::Polarizer { .. } => {
                    raw.push(Raw::Hit { surf: hit.surf, elem: s.elem, br: Br::Pass, at: p, d_in: ray.dir, d_out: ray.dir });
                }
                SurfKind::Detector { det, transparent } => {
                    opls.push((*det, ray.opl));
                    if *transparent {
                        raw.push(Raw::Probe { det: *det, at: p });
                    } else {
                        raw.push(Raw::Detector { det: *det, at: p });
                        break;
                    }
                }
                SurfKind::Absorber => break,
            }
        }
        if raw.iter().any(|r| matches!(r, Raw::Probe { .. } | Raw::Detector { .. })) {
            // truncate after the last detector
            let last = raw.iter().rposition(|r| matches!(r, Raw::Probe { .. } | Raw::Detector { .. })).unwrap();
            raw.truncate(last + 1);
            self.paths.push((raw, ray.power, opls));
        }
    }
}

fn group(world: &World, src_origin: Vec3, raw: &[Raw]) -> Vec<PStep> {
    let mut out: Vec<PStep> = vec![];
    let mut prev_pt = src_origin;
    let mut i = 0;
    while i < raw.len() {
        match &raw[i] {
            Raw::Hit { elem, at, d_in, .. } => {
                let mut j = i;
                let mut hits = vec![];
                let mut exit = *at;
                let mut d_out = *d_in;
                while j < raw.len() {
                    if let Raw::Hit { surf, elem: e2, br, at: a2, d_out: o2, .. } = &raw[j] {
                        if e2 != elem {
                            break;
                        }
                        hits.push((*surf, *br));
                        exit = *a2;
                        d_out = *o2;
                        j += 1;
                    } else {
                        break;
                    }
                }
                let el = &world.elements[world.elem_of[*elem].unwrap()];
                let gap = (*at - prev_pt).norm();
                let delta_in = el.radius.min(0.5 * gap).max(1e-3);
                out.push(PStep::Element { elem: *elem, hits, entry: *at, d_in: *d_in, exit, d_out, delta_in });
                prev_pt = exit;
                i = j;
            }
            Raw::Aperture { surf, at } => {
                out.push(PStep::Aperture { surf: *surf, at: *at });
                prev_pt = *at;
                i += 1;
            }
            Raw::Probe { det, at } => {
                out.push(PStep::Probe { det: *det, at: *at });
                prev_pt = *at;
                i += 1;
            }
            Raw::Detector { det, at } => {
                out.push(PStep::Detector { det: *det, at: *at });
                prev_pt = *at;
                i += 1;
            }
        }
    }
    out
}

// ------------------------------------------------------------------------------------------
// Sampled field
// ------------------------------------------------------------------------------------------

/// Gaussian pilot beam for one transverse axis: z = position relative to its waist (mm, in
/// the current medium), zr = Rayleigh range.
#[derive(Clone, Copy, Debug)]
struct Pilot {
    z: f64,
    zr: f64,
    /// 1/e² waist radius (may exceed the diffraction limit for aberrated / partially coherent beams)
    w0: f64,
}

impl Pilot {
    fn near(&self) -> bool {
        self.z.abs() < self.zr
    }
    /// q = z − i·zR (field ∝ exp(i k r²/2q), e^{−iωt} convention)
    fn q(&self) -> C64 {
        c(self.z, -self.zr)
    }
    fn from_q(q: C64, lam: f64) -> Pilot {
        let zr = q.im.abs().max(1e-12);
        Pilot { z: q.re, zr, w0: (zr * lam / PI).sqrt() }
    }
    fn w(&self, _lam: f64) -> f64 {
        self.w0 * (1.0 + (self.z / self.zr).powi(2)).sqrt()
    }
    /// ~99.7 % angular half-width of the beam (3σ of the angular distribution)
    fn theta3(&self) -> f64 {
        1.5 * self.w0 / self.zr
    }
    fn ref_radius(&self) -> f64 {
        if self.near() { f64::INFINITY } else { self.z }
    }
}

#[derive(Clone)]
struct Field {
    n: usize,
    d: [f64; 2],
    /// e[k][iy*n + ix], k = transverse component along u[k]
    e: [Vec<C64>; 2],
    /// reference-sphere radius per axis: stored = actual · exp(−iπ x²/(λ R))
    rref: [f64; 2],
    pilot: [Pilot; 2],
    lam: f64,     // wavelength in the ambient medium (mm)
    lam0: f64,    // vacuum wavelength (mm)
    n_med: f64,
    origin: Vec3,
    dir: Vec3,
    u: [Vec3; 2],
    /// accumulated optical path length of the chief (mm)
    opl: f64,
    /// largest fraction of the *source* power found at the grid border so far
    aliasing: f64,
    /// source power (for power-weighted diagnostics)
    p_src: f64,
    /// index of the source in `World::sources`
    src: usize,
}

struct Ffts {
    fwd: Arc<dyn Fft<f64>>,
    inv: Arc<dyn Fft<f64>>,
}

impl Field {
    fn coord(&self, i: usize, ax: usize) -> f64 {
        (i as f64 - (self.n / 2) as f64) * self.d[ax]
    }
    fn power(&self) -> f64 {
        let s: f64 = self.e.iter().flat_map(|v| v.iter()).map(|z| z.norm_sqr()).sum();
        s * self.d[0] * self.d[1]
    }
    fn max_abs2(&self) -> f64 {
        (0..self.n * self.n).map(|i| self.e[0][i].norm_sqr() + self.e[1][i].norm_sqr()).fold(0.0, f64::max)
    }
    /// fraction of power in the outer 1/16 border of the grid (aliasing indicator)
    fn edge_fraction(&self) -> f64 {
        let n = self.n;
        let b = (n / 16).max(1);
        let mut edge = 0.0;
        let mut tot = 0.0;
        for iy in 0..n {
            for ix in 0..n {
                let p = self.e[0][iy * n + ix].norm_sqr() + self.e[1][iy * n + ix].norm_sqr();
                tot += p;
                if ix < b || iy < b || ix >= n - b || iy >= n - b {
                    edge += p;
                }
            }
        }
        if tot > 0.0 { edge / tot } else { 0.0 }
    }

    /// Multiply by exp(iπ x²/λ · (1/R_old − 1/R_new)) along an axis and set the new reference.
    fn set_ref(&mut self, ax: usize, r_new: f64) {
        let r_old = self.rref[ax];
        let inv = |r: f64| if r.is_finite() { 1.0 / r } else { 0.0 };
        let k = PI / self.lam * (inv(r_old) - inv(r_new));
        if k != 0.0 {
            let n = self.n;
            for i in 0..n {
                let x = self.coord(i, ax);
                let ph = c(0.0, k * x * x).exp();
                for j in 0..n {
                    let idx = if ax == 0 { j * n + i } else { i * n + j };
                    self.e[0][idx] *= ph;
                    self.e[1][idx] *= ph;
                }
            }
        }
        self.rref[ax] = r_new;
    }

    /// Apply a 1D operation to every line along `ax`.
    fn lines<F: Fn(&mut [C64]) + Sync>(&mut self, ax: usize, f: F) {
        let n = self.n;
        for comp in 0..2 {
            let data = &mut self.e[comp];
            if ax == 0 {
                data.par_chunks_mut(n).for_each(|row| f(row));
            } else {
                let mut cols: Vec<Vec<C64>> = (0..n).map(|ix| (0..n).map(|iy| data[iy * n + ix]).collect()).collect();
                cols.par_iter_mut().for_each(|col| f(col));
                for (ix, col) in cols.iter().enumerate() {
                    for (iy, v) in col.iter().enumerate() {
                        data[iy * n + ix] = *v;
                    }
                }
            }
        }
    }
}

/// Centred DFT (x = (i − N/2)·d ↔ f = (k − N/2)/(N d)), N divisible by 4.
fn centred_fft(fft: &Arc<dyn Fft<f64>>, v: &mut [C64]) {
    for (i, z) in v.iter_mut().enumerate() {
        if i % 2 == 1 {
            *z = -*z;
        }
    }
    fft.process(v);
    for (i, z) in v.iter_mut().enumerate() {
        if i % 2 == 1 {
            *z = -*z;
        }
    }
}

/// Paraxial plane-to-plane propagation along one axis.
fn pwp_axis(f: &mut Field, ax: usize, l: f64, ff: &Ffts) {
    if l == 0.0 {
        return;
    }
    let n = f.n;
    let lam = f.lam;
    let d = f.d[ax];
    let fwd = ff.fwd.clone();
    let inv = ff.inv.clone();
    f.lines(ax, move |line| {
        centred_fft(&fwd, line);
        for (k, z) in line.iter_mut().enumerate() {
            let fx = (k as f64 - (n / 2) as f64) / (n as f64 * d);
            *z *= c(0.0, -PI * lam * l * fx * fx).exp();
        }
        centred_fft(&inv, line);
        let s = 1.0 / n as f64;
        line.iter_mut().for_each(|z| *z *= s);
    });
}

/// Exact (non-paraxial) angular-spectrum propagation over distance l, both axes plane-referenced.
fn pwp_exact(f: &mut Field, l: f64, ff: &Ffts) {
    if l == 0.0 {
        return;
    }
    let n = f.n;
    let lam = f.lam;
    let (dx, dy) = (f.d[0], f.d[1]);
    let fwd = ff.fwd.clone();
    f.lines(0, |line| centred_fft(&fwd, line));
    let fwd = ff.fwd.clone();
    f.lines(1, |line| centred_fft(&fwd, line));
    for comp in 0..2 {
        f.e[comp].par_chunks_mut(n).enumerate().for_each(|(iy, row)| {
            let fy = (iy as f64 - (n / 2) as f64) / (n as f64 * dy);
            for (ix, z) in row.iter_mut().enumerate() {
                let fx = (ix as f64 - (n / 2) as f64) / (n as f64 * dx);
                let s = 1.0 / (lam * lam) - fx * fx - fy * fy;
                if s <= 0.0 {
                    *z = c(0.0, 0.0); // evanescent
                } else {
                    // remove the on-axis carrier e^{ikl}; it is tracked in the chief OPL
                    *z *= c(0.0, 2.0 * PI * l * (s.sqrt() - 1.0 / lam)).exp();
                }
            }
        });
    }
    let inv = ff.inv.clone();
    f.lines(0, |line| centred_fft(&inv, line));
    let inv = ff.inv.clone();
    f.lines(1, |line| centred_fft(&inv, line));
    let s = 1.0 / (n * n) as f64;
    for comp in 0..2 {
        f.e[comp].iter_mut().for_each(|z| *z *= s);
    }
}

/// Single-FFT Fresnel transform along one axis over distance z from a plane whose stored
/// field has reference radius `f.rref[ax]`, to a plane stored with reference radius r_out.
/// Output spacing λ|z|/(N d).
fn fresnel_axis(f: &mut Field, ax: usize, z: f64, r_out: f64, ff: &Ffts) {
    if z.abs() < 1e-12 {
        f.set_ref(ax, r_out);
        return;
    }
    let n = f.n;
    let lam = f.lam;
    let d = f.d[ax];
    let r_in = f.rref[ax];
    let inv_r = |r: f64| if r.is_finite() { 1.0 / r } else { 0.0 };
    let a_in = PI / lam * (inv_r(r_in) + 1.0 / z);
    let d_out = lam * z.abs() / (n as f64 * d);
    let a_out = PI / lam * (1.0 / z - inv_r(r_out));
    // 1/√(iλz) · d
    let amp = d / (lam * z.abs()).sqrt();
    let pre = c(0.0, if z > 0.0 { -PI / 4.0 } else { PI / 4.0 }).exp() * amp;
    let fft = if z > 0.0 { ff.fwd.clone() } else { ff.inv.clone() };
    let half = (n / 2) as f64;
    f.lines(ax, move |line| {
        for (i, v) in line.iter_mut().enumerate() {
            let x = (i as f64 - half) * d;
            *v *= c(0.0, a_in * x * x).exp();
        }
        centred_fft(&fft, line);
        for (k, v) in line.iter_mut().enumerate() {
            let xo = (k as f64 - half) * d_out;
            *v *= pre * c(0.0, a_out * xo * xo).exp();
        }
    });
    f.d[ax] = d_out;
    f.rref[ax] = r_out;
}

/// Free-space propagation by l (mm) along the chief direction.
///
/// Per axis: the angular spectrum (no change of sampling, exact spectrum preservation) is
/// used whenever the field is plane-referenced and the beam's actual angular content
/// (from the aberration-aware pilot) keeps it inside the grid over the distance; otherwise the
/// field is taken to the pilot waist and single-FFT Fresnel transforms (waist ↔ spherical
/// reference) rescale the grid.
fn propagate(f: &mut Field, l: f64, ff: &Ffts) {
    if l.abs() < 1e-12 {
        return;
    }
    let n = f.n as f64;
    // can the angular spectrum carry this axis over `dist` on spacing d without wrap-around?
    let as_ok = |p: &Pilot, d: f64, from_z: f64, dist: f64| {
        let w_start = p.w0 * (1.0 + (from_z / p.zr).powi(2)).sqrt();
        let w_end = p.w0 * (1.0 + ((from_z + dist) / p.zr).powi(2)).sqrt();
        1.6 * w_start.max(w_end) + p.theta3() * dist.abs() * 0.25 <= 0.5 * n * d
    };
    let plan: Vec<bool> = (0..2).map(|a| !f.rref[a].is_finite() && as_ok(&f.pilot[a], f.d[a], f.pilot[a].z, l)).collect();
    if plan[0] && plan[1] {
        pwp_exact(f, l, ff);
    } else {
        for a in 0..2 {
            let p = f.pilot[a];
            let zt = p.z + l;
            if plan[a] {
                pwp_axis(f, a, l, ff);
                continue;
            }
            // 1) to the pilot waist
            if f.rref[a].is_finite() {
                if (f.rref[a] - p.z).abs() > 1e-9 * p.z.abs().max(1.0) {
                    f.set_ref(a, p.z);
                }
                fresnel_axis(f, a, -p.z, f64::INFINITY, ff);
            } else {
                pwp_axis(f, a, -p.z, ff);
            }
            // 2) waist → target
            let at_waist = Pilot { z: 0.0, ..p };
            if as_ok(&at_waist, f.d[a], 0.0, zt) || zt.abs() < p.zr {
                pwp_axis(f, a, zt, ff);
            } else {
                fresnel_axis(f, a, zt, zt, ff);
            }
        }
    }
    for a in 0..2 {
        f.pilot[a].z += l;
    }
    f.origin = f.origin + f.dir * l;
    f.opl += f.n_med * l;
    // power-weighted: a weak ghost spilling over the border matters little
    f.aliasing = f.aliasing.max(f.edge_fraction() * f.power() / f.p_src.max(1e-300));
}

fn propagate_to(f: &mut Field, at: Vec3, ff: &Ffts) {
    let l = (at - f.origin).dot(f.dir);
    propagate(f, l, ff);
}

/// Stored value at transverse coordinates (s, t) by bilinear interpolation (per component).
fn sample(f: &Field, s: f64, t: f64) -> [C64; 2] {
    let n = f.n;
    let gx = s / f.d[0] + (n / 2) as f64;
    let gy = t / f.d[1] + (n / 2) as f64;
    if gx < 0.0 || gy < 0.0 || gx >= (n - 1) as f64 || gy >= (n - 1) as f64 {
        return [c(0.0, 0.0); 2];
    }
    let (ix, iy) = (gx.floor() as usize, gy.floor() as usize);
    let (fx, fy) = (gx - ix as f64, gy - iy as f64);
    let mut out = [c(0.0, 0.0); 2];
    for k in 0..2 {
        let e = &f.e[k];
        out[k] = e[iy * n + ix] * ((1.0 - fx) * (1.0 - fy)) + e[iy * n + ix + 1] * (fx * (1.0 - fy)) + e[(iy + 1) * n + ix] * ((1.0 - fx) * fy) + e[(iy + 1) * n + ix + 1] * (fx * fy);
    }
    out
}

/// Actual complex field vector at a world point near the field plane.
fn field_at(f: &Field, p: Vec3) -> CVec3 {
    let v = p - f.origin;
    let (s, t, zeta) = (v.dot(f.u[0]), v.dot(f.u[1]), v.dot(f.dir));
    let st = sample(f, s, t);
    let inv = |r: f64| if r.is_finite() { 1.0 / r } else { 0.0 };
    let ph = PI / f.lam * (s * s * inv(f.rref[0]) + t * t * inv(f.rref[1])) + 2.0 * PI / f.lam * zeta + 2.0 * PI / f.lam0 * f.opl;
    let e = c(0.0, ph).exp();
    CVec3::real_times(f.u[0], st[0] * e).add(&CVec3::real_times(f.u[1], st[1] * e))
}

// ------------------------------------------------------------------------------------------
// Element ray mapping
// ------------------------------------------------------------------------------------------

/// Nearest hit restricted to one element's surfaces and meshes.
pub(crate) fn nearest_in(world: &World, el: &ElemInfo, pos: Vec3, dir: Vec3) -> Option<(f64, usize, Vec3)> {
    let mut best: Option<(f64, usize, Vec3)> = None;
    let mut best_t = f64::INFINITY;
    let mut ts = [0.0; 2];
    for &mi in &el.meshes {
        let m = &world.meshes[mi];
        let o = m.frame.to_local_point(pos);
        let d = m.frame.to_local_dir(dir);
        if let Some((t, _)) = m.mesh.intersect(o, d, T_MIN, best_t) {
            best_t = t;
            best = Some((t, world.surfaces.len() + mi, o + d * t));
        }
    }
    for si in el.surfaces.clone() {
        let s = &world.surfaces[si];
        let o = s.frame.to_local_point(pos);
        let d = s.frame.to_local_dir(dir);
        let n = s.shape.intersect(o, d, &mut ts);
        for &t in &ts[..n] {
            if t >= best_t {
                break;
            }
            let p = o + d * t;
            if s.bound.contains(p) {
                best_t = t;
                best = Some((t, si, p));
                break;
            }
        }
    }
    best
}

/// Trace a ray through a fixed sequence of element interactions. Returns None if the ray is
/// blocked (hits another surface of the element, an edge or a mount) or the branch is absent.
fn trace_fixed(world: &World, el: &ElemInfo, hits: &[(usize, Br)], mut ray: Ray) -> Option<Ray> {
    for &(surf, br) in hits {
        let (t, si, pl) = nearest_in(world, el, ray.pos, ray.dir)?;
        if si != surf {
            return None;
        }
        let s = &world.surfaces[si];
        let med = &world.media[ray.medium];
        ray.power *= (-med.mat.alpha_per_mm(ray.wl) * t).exp();
        if let (Some(ax), Some(ne)) = (med.optic_axis, med.mat.index_e(ray.wl)) {
            ray.e = birefringent_retard(&ray.e, ray.dir, ax, med.mat.index(ray.wl).re, ne.re, ray.wl, t);
        }
        ray.opl += med.mat.index(ray.wl).re * t;
        ray.pos = ray.pos + ray.dir * t;
        match (&s.kind, br) {
            (SurfKind::Interface { .. }, Br::R | Br::T) => {
                let n_w = s.frame.to_world_dir(s.shape.normal(pl));
                let (sp, _) = interface_split(world, &ray, si, n_w);
                let k = if br == Br::R { sp.r } else { sp.t }?;
                let pos = ray.pos;
                ray = k;
                ray.pos = pos;
            }
            (SurfKind::Grating { lines_per_mm, reflective, eff, scale }, Br::Order(m)) => {
                let g = s.frame.rot.col(0);
                let o = grating_orders(world, &ray, *lines_per_mm, *reflective, eff, *scale, s.frame.rot.col(2), g);
                let (dir, e, _) = o.into_iter().find(|x| x.2 == m)?;
                // grating phase: m·K·x  →  optical path m·λ₀·(lines/mm)·x
                ray.opl += m as f64 * ray.wl * 1e-3 * lines_per_mm * (ray.pos - s.frame.origin).dot(g);
                ray.dir = dir;
                ray.power *= e;
                let ev = ray.e.add(&CVec3::real_times(dir, -ray.e.proj(dir)));
                ray.e = ev.normalized();
            }
            (SurfKind::Polarizer { axis_local, t_pass, t_block }, Br::Pass) => {
                let ax = s.frame.to_world_dir(*axis_local);
                let a = (ax - ray.dir * ax.dot(ray.dir)).normalize();
                let b = ray.dir.cross(a);
                let e2 = CVec3::real_times(a, ray.e.proj(a) * t_pass.sqrt()).add(&CVec3::real_times(b, ray.e.proj(b) * t_block.sqrt()));
                ray.power *= e2.norm2();
                ray.e = e2.normalized();
            }
            _ => return None,
        }
        if ray.power <= 0.0 {
            return None;
        }
    }
    Some(ray)
}

struct Traced {
    ok: bool,
    x: [f64; 2],
    /// reduced slopes n·(dir·u)/(dir·d) on the exit plane
    u: [f64; 2],
    /// Jones columns: output vector for input polarisation u_in[b]
    j: [CVec3; 2],
    opl: f64,
}

fn launch(world: &World, el: &ElemInfo, hits: &[(usize, Br)], pos: Vec3, dir: Vec3, e_in: [Vec3; 2], wl_um: f64, out_o: Vec3, out_d: Vec3, out_u: [Vec3; 2]) -> Traced {
    let fail = Traced { ok: false, x: [0.0; 2], u: [0.0; 2], j: [CVec3::default(); 2], opl: 0.0 };
    let mut res = fail;
    for b in 0..2 {
        // field component must be transverse to the launched direction
        let ev = (e_in[b] - dir * e_in[b].dot(dir)).normalize();
        let r = Ray { pos, dir, wl: wl_um, e: CVec3::from_real(ev), power: 1.0, launch_power: 1.0, opl: 0.0, medium: AMBIENT, depth: 0, order: 0, source: 0, record: false, kvec: None };
        let Some(mut r) = trace_fixed(world, el, hits, r) else { return Traced { ok: false, ..res } };
        if r.medium != AMBIENT {
            return Traced { ok: false, ..res };
        }
        // to the exit plane (negative distances allowed: virtual extension in ambient)
        let den = r.dir.dot(out_d);
        if den.abs() < 1e-9 {
            return Traced { ok: false, ..res };
        }
        let t = (out_o - r.pos).dot(out_d) / den;
        r.pos = r.pos + r.dir * t;
        r.opl += world.media[AMBIENT].mat.index(wl_um).re * t;
        let rel = r.pos - out_o;
        res.x = [rel.dot(out_u[0]), rel.dot(out_u[1])];
        res.opl = r.opl;
        let n_amb = world.media[AMBIENT].mat.index(wl_um).re;
        let dz = r.dir.dot(out_d);
        res.u = [n_amb * r.dir.dot(out_u[0]) / dz, n_amb * r.dir.dot(out_u[1]) / dz];
        res.j[b] = r.e.scale(c(r.power.max(0.0).sqrt(), 0.0));
        res.ok = true;
    }
    res
}

/// Map the field through an element. Returns the field on the exit plane.
fn element_step(world: &World, f: &Field, elem: usize, hits: &[(usize, Br)], exit: Vec3, d_out: Vec3, warn: &mut Vec<String>) -> Option<Field> {
    let el = &world.elements[world.elem_of[elem]?];
    let n = f.n;
    let wl_um = f.lam0 * 1e3;
    let (u0, u1) = basis(d_out);
    let out_u = [u0, u1];
    let km = 2.0 * PI / f.lam;
    let inv = |r: f64| if r.is_finite() { 1.0 / r } else { 0.0 };

    // chief reference ray from the entry-plane centre along the chief direction
    let chief = launch(world, el, hits, f.origin, f.dir, f.u, wl_um, exit, d_out, out_u);
    if !chief.ok {
        warn.push(format!("wave: chief ray blocked in {}", el.name));
        return None;
    }
    let opl_c = chief.opl;

    // element ABCD (pilot update) from parabasal rays
    let n_amb = f.n_med;
    let mut m = [[0.0; 4]; 4];
    for jcol in 0..4 {
        let h = if jcol < 2 { 1e-3 } else { 1e-5 };
        let mut v = [[0.0; 4]; 2];
        for (si, sg) in [1.0, -1.0].iter().enumerate() {
            let (mut p, mut d) = (f.origin, f.dir);
            match jcol {
                0 => p = p + f.u[0] * (h * sg),
                1 => p = p + f.u[1] * (h * sg),
                2 => d = (d + f.u[0] * (h * sg / n_amb)).normalize(),
                _ => d = (d + f.u[1] * (h * sg / n_amb)).normalize(),
            }
            let r = Ray { pos: p, dir: d, wl: wl_um, e: CVec3::from_real(f.u[0]), power: 1.0, launch_power: 1.0, opl: 0.0, medium: AMBIENT, depth: 0, order: 0, source: 0, record: false, kvec: None };
            let mut r = trace_fixed(world, el, hits, r)?;
            let t = (exit - r.pos).dot(d_out) / r.dir.dot(d_out);
            r.pos = r.pos + r.dir * t;
            let rel = r.pos - exit;
            let dz = r.dir.dot(d_out);
            v[si] = [rel.dot(out_u[0]), rel.dot(out_u[1]), n_amb * r.dir.dot(out_u[0]) / dz, n_amb * r.dir.dot(out_u[1]) / dz];
        }
        for i in 0..4 {
            m[i][jcol] = (v[0][i] - v[1][i]) / (2.0 * h);
        }
    }
    let mut pilot = f.pilot;
    for a in 0..2 {
        let q = f.pilot[a].q() / n_amb;
        let (aa, bb, cc, dd) = (m[a][a], m[a][a + 2], m[a + 2][a], m[a + 2][a + 2]);
        let qn = (q * aa + bb) / (q * cc + dd);
        pilot[a] = Pilot::from_q(qn * n_amb, f.lam);
    }

    // launch the grid
    let thr = f.max_abs2() * 1e-9;
    let mut idxs = vec![];
    for iy in 0..n {
        for ix in 0..n {
            let k = iy * n + ix;
            if f.e[0][k].norm_sqr() + f.e[1][k].norm_sqr() > thr {
                idxs.push((ix, iy));
            }
        }
    }
    // include the 1-cell neighbourhood so every significant sample has complete triangles
    let mut need = vec![false; n * n];
    for &(ix, iy) in &idxs {
        for dy in -1i64..=1 {
            for dx in -1i64..=1 {
                let (x, y) = (ix as i64 + dx, iy as i64 + dy);
                if x >= 0 && y >= 0 && (x as usize) < n && (y as usize) < n {
                    need[y as usize * n + x as usize] = true;
                }
            }
        }
    }
    let phase_grad = |ix: usize, iy: usize, ax: usize| -> f64 {
        let k = iy * n + ix;
        let comp = if f.e[0][k].norm_sqr() >= f.e[1][k].norm_sqr() { 0 } else { 1 };
        let e = &f.e[comp];
        let (lo, hi) = if ax == 0 {
            (if ix > 0 { k - 1 } else { k }, if ix + 1 < n { k + 1 } else { k })
        } else {
            (if iy > 0 { k - n } else { k }, if iy + 1 < n { k + n } else { k })
        };
        let span = ((hi as i64 - lo as i64).abs() as f64) / if ax == 0 { 1.0 } else { n as f64 };
        if span == 0.0 || e[hi].norm_sqr() == 0.0 || e[lo].norm_sqr() == 0.0 {
            return 0.0;
        }
        (e[hi] * e[lo].conj()).arg() / (span * f.d[ax])
    };
    let traced: Vec<Option<(Traced, [C64; 2], f64)>> = (0..n * n)
        .into_par_iter()
        .map(|k| {
            if !need[k] {
                return None;
            }
            let (ix, iy) = (k % n, k / n);
            let (x, y) = (f.coord(ix, 0), f.coord(iy, 1));
            let gx = phase_grad(ix, iy, 0) + 2.0 * PI * x * inv(f.rref[0]) / f.lam;
            let gy = phase_grad(ix, iy, 1) + 2.0 * PI * y * inv(f.rref[1]) / f.lam;
            let (sx, sy) = (gx / km, gy / km);
            let s2 = sx * sx + sy * sy;
            if s2 >= 1.0 {
                return None;
            }
            let dir = (f.u[0] * sx + f.u[1] * sy + f.dir * (1.0 - s2).sqrt()).normalize();
            let pos = f.origin + f.u[0] * x + f.u[1] * y;
            let tr = launch(world, el, hits, pos, dir, f.u, wl_um, exit, d_out, out_u);
            if !tr.ok {
                return None;
            }
            // V = J · S (smooth), Φ = reference phase + k₀ (OPL − OPL_c)
            let s = [f.e[0][k], f.e[1][k]];
            let mut v = [c(0.0, 0.0); 2];
            for a in 0..2 {
                for b in 0..2 {
                    v[a] += tr.j[b].proj(out_u[a]) * s[b];
                }
            }
            let rho = PI / f.lam * (x * x * inv(f.rref[0]) + y * y * inv(f.rref[1]));
            let phi = rho + 2.0 * PI / f.lam0 * (tr.opl - opl_c);
            Some((tr, v, phi))
        })
        .collect();

    // output sampling: scale from intensity-weighted footprints
    let (mut w_in, mut sx_in, mut sy_in, mut sx_out, mut sy_out) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let mut blocked = 0.0;
    for (k, t) in traced.iter().enumerate() {
        let p = f.e[0][k].norm_sqr() + f.e[1][k].norm_sqr();
        match t {
            Some((tr, _, _)) => {
                let (x, y) = (f.coord(k % n, 0), f.coord(k / n, 1));
                w_in += p;
                sx_in += p * x * x;
                sy_in += p * y * y;
                sx_out += p * tr.x[0] * tr.x[0];
                sy_out += p * tr.x[1] * tr.x[1];
            }
            None => blocked += p,
        }
    }
    if w_in <= 0.0 {
        warn.push(format!("wave: field fully blocked in {}", el.name));
        return None;
    }
    let _ = blocked;
    let scale = |a: f64, b: f64| if a > 0.0 && b > 0.0 { (b / a).sqrt().clamp(1e-3, 1e3) } else { 1.0 };
    let mut d_new = [f.d[0] * scale(sx_in, sx_out), f.d[1] * scale(sy_in, sy_out)];

    // Pilot from the actual second moments of the mapped rays (geometric spread incl.
    // aberrations) plus the diffraction-limited angular spread. Reduces to the paraxial
    // Gaussian pilot for an aberration-free element; prevents an aberrated focus from
    // being sampled on a grid sized for the diffraction limit.
    let mut mom = [[0.0f64; 5]; 2]; // Σp, Σx, Σu, Σx², Σu², Σxu  (per axis, folded)
    let mut mxu = [0.0f64; 2];
    for (k, t) in traced.iter().enumerate() {
        if let Some((tr, _, _)) = t {
            let p = f.e[0][k].norm_sqr() + f.e[1][k].norm_sqr();
            for a in 0..2 {
                mom[a][0] += p;
                mom[a][1] += p * tr.x[a];
                mom[a][2] += p * tr.u[a];
                mom[a][3] += p * tr.x[a] * tr.x[a];
                mom[a][4] += p * tr.u[a] * tr.u[a];
                mxu[a] += p * tr.x[a] * tr.u[a];
            }
        }
    }
    for a in 0..2 {
        let w0 = mom[a][0];
        if w0 <= 0.0 {
            continue;
        }
        let (mx, mu) = (mom[a][1] / w0, mom[a][2] / w0);
        let sxx = (mom[a][3] / w0 - mx * mx).max(1e-30);
        let suu_geo = (mom[a][4] / w0 - mu * mu).max(0.0);
        let sxu = mxu[a] / w0 - mx * mu;
        // diffraction: σ_u ≥ λ₀/(4π σ_x) (reduced slopes, vacuum wavelength)
        let suu = suu_geo + (f.lam0 / (4.0 * PI * sxx.sqrt())).powi(2);
        // waist of the moment beam: x²(L) = sxx + 2L sxu + L² suu (L in reduced units ≈ n·z)
        let l_w = -sxu / suu;
        let s0 = (sxx - sxu * sxu / suu).max(1e-30);
        let geo = Pilot { z: -l_w * n_amb, zr: n_amb * s0.sqrt() / suu.sqrt(), w0: 2.0 * s0.sqrt() };
        // keep the paraxial pilot unless the moment beam is clearly larger (aberrations)
        let par = pilot[a];
        let w_par_waist = (par.zr * f.lam / PI).sqrt();
        let w_geo_waist = 2.0 * s0.sqrt();
        if w_geo_waist > 1.5 * w_par_waist {
            pilot[a] = geo;
        }
    }
    let rref_new = [pilot[0].ref_radius(), pilot[1].ref_radius()];

    // Sampling: residual ray angles relative to the reference sphere give the local spatial
    // frequency of the stored field. Spacing = min(fill-preserving spacing, Nyquist spacing);
    // the grid must still cover the beam footprint, otherwise N is too small.
    let inv_r = |r: f64| if r.is_finite() { 1.0 / r } else { 0.0 };
    let pmax = traced.iter().enumerate().filter_map(|(k, t)| t.as_ref().map(|_| f.e[0][k].norm_sqr() + f.e[1][k].norm_sqr())).fold(0.0, f64::max);
    let mut res_max = [0.0f64; 2];
    let mut x_max = [0.0f64; 2];
    for (k, t) in traced.iter().enumerate() {
        if let Some((tr, _, _)) = t {
            let p = f.e[0][k].norm_sqr() + f.e[1][k].norm_sqr();
            if p < 1e-6 * pmax {
                continue;
            }
            for a in 0..2 {
                x_max[a] = x_max[a].max(tr.x[a].abs());
                if p >= 1e-3 * pmax {
                    res_max[a] = res_max[a].max((tr.u[a] / n_amb - tr.x[a] * inv_r(rref_new[a])).abs());
                }
            }
        }
    }
    let mut n_req: usize = 0;
    for a in 0..2 {
        if res_max[a] > 0.0 {
            // ½ of Nyquist: the extreme (marginal) rays then occupy ≤ half the far-field grid,
            // leaving room for them to spread beyond the focus without wrap-around
            let d_nyq = 0.5 * f.lam / (2.0 * res_max[a]);
            if d_nyq < d_new[a] {
                d_new[a] = d_nyq;
            }
            // grid needed for ≈1 % accuracy near the focus: 4× finer than the guard-banded
            // Nyquist spacing (empirical convergence on an f/1.6 singlet, see tests)
            let span = 2.2 * x_max[a];
            let n_acc = (span / (0.25 * d_nyq)).log2().ceil().exp2() as usize;
            if n_acc > n {
                n_req = n_req.max(n_acc);
            }
        }
    }

    let mut out = Field {
        n,
        d: d_new,
        e: [vec![c(0.0, 0.0); n * n], vec![c(0.0, 0.0); n * n]],
        rref: rref_new,
        pilot,
        lam: f.lam,
        lam0: f.lam0,
        n_med: f.n_med,
        origin: exit,
        dir: d_out,
        u: out_u,
        opl: f.opl + opl_c,
        aliasing: f.aliasing,
        p_src: f.p_src,
        src: f.src,
    };

    // rasterise triangles
    let a_in = 0.5 * f.d[0] * f.d[1];
    let half = (n / 2) as f64;
    for iy in 0..n - 1 {
        for ix in 0..n - 1 {
            let ks = [iy * n + ix, iy * n + ix + 1, (iy + 1) * n + ix, (iy + 1) * n + ix + 1];
            if ks.iter().any(|k| traced[*k].is_none()) {
                continue;
            }
            for tri in [[ks[0], ks[1], ks[3]], [ks[0], ks[3], ks[2]]] {
                let t: Vec<&(Traced, [C64; 2], f64)> = tri.iter().map(|k| traced[*k].as_ref().unwrap()).collect();
                let p: Vec<[f64; 2]> = t.iter().map(|q| q.0.x).collect();
                let area = 0.5 * ((p[1][0] - p[0][0]) * (p[2][1] - p[0][1]) - (p[2][0] - p[0][0]) * (p[1][1] - p[0][1]));
                if area.abs() < 1e-300 {
                    continue;
                }
                let amp = (a_in / area.abs()).sqrt();
                let gx: Vec<f64> = p.iter().map(|q| q[0] / d_new[0] + half).collect();
                let gy: Vec<f64> = p.iter().map(|q| q[1] / d_new[1] + half).collect();
                let x0 = gx.iter().cloned().fold(f64::MAX, f64::min).ceil().max(0.0) as usize;
                let x1 = gx.iter().cloned().fold(f64::MIN, f64::max).floor().min((n - 1) as f64);
                let y0 = gy.iter().cloned().fold(f64::MAX, f64::min).ceil().max(0.0) as usize;
                let y1 = gy.iter().cloned().fold(f64::MIN, f64::max).floor().min((n - 1) as f64);
                if x1 < 0.0 || y1 < 0.0 {
                    continue;
                }
                // a ray-tube triangle spanning a large part of the output grid comes from rays
                // grazing an edge or crossing a caustic inside the element; it carries no
                // meaningful field and would cost O(N²) per triangle — skip it
                if (x1 - x0 as f64) * (y1 - y0 as f64) > (n * n) as f64 / 64.0 {
                    continue;
                }
                for oy in y0..=(y1 as usize) {
                    for ox in x0..=(x1 as usize) {
                        let (px, py) = (ox as f64, oy as f64);
                        let l1 = ((gy[1] - gy[2]) * (px - gx[2]) + (gx[2] - gx[1]) * (py - gy[2])) / ((gy[1] - gy[2]) * (gx[0] - gx[2]) + (gx[2] - gx[1]) * (gy[0] - gy[2]));
                        let l2 = ((gy[2] - gy[0]) * (px - gx[2]) + (gx[0] - gx[2]) * (py - gy[2])) / ((gy[1] - gy[2]) * (gx[0] - gx[2]) + (gx[2] - gx[1]) * (gy[0] - gy[2]));
                        let l3 = 1.0 - l1 - l2;
                        let eps = -1e-9;
                        if l1 < eps || l2 < eps || l3 < eps {
                            continue;
                        }
                        let phi = l1 * t[0].2 + l2 * t[1].2 + l3 * t[2].2;
                        let xo = (px - half) * d_new[0];
                        let yo = (py - half) * d_new[1];
                        let rho_out = PI / out.lam * (xo * xo * inv(rref_new[0]) + yo * yo * inv(rref_new[1]));
                        let e = c(0.0, phi - rho_out).exp() * amp;
                        let k = oy * n + ox;
                        if out.e[0][k] != c(0.0, 0.0) || out.e[1][k] != c(0.0, 0.0) {
                            continue; // sample already set by an adjacent triangle (shared edge)
                        }
                        for a in 0..2 {
                            out.e[a][k] = (t[0].1[a] * l1 + t[1].1[a] * l2 + t[2].1[a] * l3) * e;
                        }
                    }
                }
            }
        }
    }
    if n_req > n {
        // structured; aggregated per element and weighted by the power this branch carries
        // onward (a 4 % back-reflection that leaves as a 0.2 % ghost is not a main-beam issue)
        warn.push(format!("ABERR\t{}\t{}\t{}", el.name, n_req, out.power() / f.p_src.max(1e-300)));
    }
    Some(out)
}

/// Hard-edge aperture: re-grid small openings, then apply the binary mask.
fn aperture_step(world: &World, f: &mut Field, surf: usize, ff: &Ffts) {
    let s = &world.surfaces[surf];
    let Bound::Ring { outer, hole } = &s.bound else { return };
    let n = f.n;
    // opening half-extents projected onto the field axes (approx. from the hole bound)
    let (hx, hy) = match hole.as_ref() {
        Bound::Circle { r, .. } => (*r, *r),
        Bound::Rect { hx, hy, .. } => (*hx, *hy),
        _ => (f64::INFINITY, f64::INFINITY),
    };
    let ax_ext = |ax: usize| {
        // project the aperture's local axes onto this field axis
        let ux = s.frame.rot.col(0).dot(f.u[ax]).abs();
        let uy = s.frame.rot.col(1).dot(f.u[ax]).abs();
        hx * ux + hy * uy
    };
    let ext = [ax_ext(0), ax_ext(1)];
    // power before masking, for pilot update
    let p_before = f.power();
    for ax in 0..2 {
        let grid_half = f.d[ax] * (n / 2) as f64;
        // the opening should span ≥ 64 samples; window = N/64 × opening
        if ext[ax].is_finite() && ext[ax] > 0.0 && 2.0 * ext[ax] < grid_half * 0.5 && 2.0 * ext[ax] / f.d[ax] < 64.0 {
            let d_new = (2.0 * ext[ax] / 64.0).min(f.d[ax]);
            resample_axis(f, ax, d_new);
        }
    }
    let _ = ff;
    // Area-weighted mask: each sample transmits the fraction of its pixel that lies in the
    // opening (4×4 sub-samples). A binary centre test misjudges the edge area by ~d/D, which
    // biases the transmitted power by percents for openings spanning ~64 samples. The amplitude
    // is scaled by √coverage so that the transmitted power equals the open area.
    const SUB: usize = 4;
    let d = s.frame.to_local_dir(f.dir);
    let blocked = |p: Vec3| -> bool {
        let o = s.frame.to_local_point(p);
        let t = if d.z.abs() > 1e-12 { -o.z / d.z } else { 0.0 };
        let q = o + d * t;
        outer.contains(q) && !hole.contains(q)
    };
    for iy in 0..n {
        for ix in 0..n {
            let c0 = f.origin + f.u[0] * f.coord(ix, 0) + f.u[1] * f.coord(iy, 1);
            // fast path: centre and the four pixel corners agree
            let corner = |sx: f64, sy: f64| blocked(c0 + f.u[0] * (sx * f.d[0]) + f.u[1] * (sy * f.d[1]));
            let b0 = blocked(c0);
            if [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)].iter().all(|&(a, b)| corner(a, b) == b0) {
                if b0 {
                    f.e[0][iy * n + ix] = c(0.0, 0.0);
                    f.e[1][iy * n + ix] = c(0.0, 0.0);
                }
                continue;
            }
            let mut open = 0usize;
            for sy in 0..SUB {
                for sx in 0..SUB {
                    let (a, b) = ((sx as f64 + 0.5) / SUB as f64 - 0.5, (sy as f64 + 0.5) / SUB as f64 - 0.5);
                    if !corner(a, b) {
                        open += 1;
                    }
                }
            }
            let t = (open as f64 / (SUB * SUB) as f64).sqrt();
            f.e[0][iy * n + ix] *= t;
            f.e[1][iy * n + ix] *= t;
        }
    }
    let p_after = f.power();
    if p_before > 0.0 && p_after < 0.95 * p_before {
        // strongly clipped: pilot ≈ the opening (top-hat second-moment radius 2a/√3), keeping
        // the incident wavefront curvature
        for ax in 0..2 {
            if !ext[ax].is_finite() {
                continue;
            }
            let p = f.pilot[ax];
            let w_old = p.w(f.lam);
            let w_new = (2.0 * ext[ax] / 3f64.sqrt()).min(w_old);
            let inv_r = if p.z.abs() > 1e-12 { p.z / (p.z * p.z + p.zr * p.zr) } else { 0.0 };
            let qi = c(inv_r, f.lam / (PI * w_new * w_new));
            let q = c(1.0, 0.0) / qi;
            let np = Pilot::from_q(c(q.re, -q.im.abs()), f.lam);
            f.pilot[ax] = np;
            f.set_ref(ax, np.ref_radius());
        }
    }
}

/// Resample the stored field along one axis to a finer spacing (same N, centred).
fn resample_axis(f: &mut Field, ax: usize, d_new: f64) {
    let n = f.n;
    let d_old = f.d[ax];
    // the stored field has the reference sphere removed and is smooth; the reference phase
    // itself is analytic so it is unaffected by resampling.
    for comp in 0..2 {
        let src = f.e[comp].clone();
        for i in 0..n {
            let x = (i as f64 - (n / 2) as f64) * d_new;
            let g = x / d_old + (n / 2) as f64;
            let (g0, fr) = (g.floor(), g - g.floor());
            for j in 0..n {
                let get = |gi: f64| -> C64 {
                    if gi < 0.0 || gi >= n as f64 {
                        return c(0.0, 0.0);
                    }
                    let gi = gi as usize;
                    if ax == 0 { src[j * n + gi] } else { src[gi * n + j] }
                };
                let v = get(g0) * (1.0 - fr) + get(g0 + 1.0) * fr;
                let idx = if ax == 0 { j * n + i } else { i * n + j };
                f.e[comp][idx] = v;
            }
        }
    }
    f.d[ax] = d_new;
}

// ------------------------------------------------------------------------------------------
// Orchestration
// ------------------------------------------------------------------------------------------

#[derive(Serialize, Clone)]
pub struct WaveDetector {
    pub id: String,
    /// Coherent irradiance (W/mm²), same pixel grid as the ray-traced detector.
    pub irradiance: Vec<f64>,
    pub power_w: f64,
    pub peak_irradiance_w_mm2: f64,
    pub centroid_mm: [f64; 2],
    pub w_2sigma_mm: [f64; 2],
    pub paths: usize,
}

#[derive(Serialize, Clone)]
pub struct WavePath {
    pub source_id: String,
    pub description: String,
    pub power_fraction: f64,
}

#[derive(Serialize, Clone, Default)]
pub struct WaveReport {
    pub detectors: Vec<WaveDetector>,
    pub paths: Vec<WavePath>,
    pub wavelength_samples: usize,
    pub realizations: usize,
    pub grid: usize,
    pub elapsed_ms: f64,
    pub warnings: Vec<String>,
    #[serde(skip)]
    pub cancelled: bool,
}

/// Inverse standard-normal CDF (Acklam's rational approximation, |ε| < 1.2e-9).
fn inv_norm(p: f64) -> f64 {
    let a = [-3.969683028665376e+01, 2.209460984245205e+02, -2.759285104469687e+02, 1.383577518672690e+02, -3.066479806614716e+01, 2.506628277459239e+00];
    let b = [-5.447609879822406e+01, 1.615858368580409e+02, -1.556989798598866e+02, 6.680131188771972e+01, -1.328068155288572e+01];
    let cc = [-7.784894002430293e-03, -3.223964580411365e-01, -2.400758277161838e+00, -2.549732539343734e+00, 4.374664141464968e+00, 2.938163982698783e+00];
    let d = [7.784695709041462e-03, 3.224671290700398e-01, 2.445134137142996e+00, 3.754408661907416e+00];
    let pl = 0.02425;
    if p < pl {
        let q = (-2.0 * p.ln()).sqrt();
        (((((cc[0] * q + cc[1]) * q + cc[2]) * q + cc[3]) * q + cc[4]) * q + cc[5]) / ((((d[0] * q + d[1]) * q + d[2]) * q + d[3]) * q + 1.0)
    } else if p > 1.0 - pl {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((cc[0] * q + cc[1]) * q + cc[2]) * q + cc[3]) * q + cc[4]) * q + cc[5]) / ((((d[0] * q + d[1]) * q + d[2]) * q + d[3]) * q + 1.0)
    } else {
        let q = p - 0.5;
        let r = q * q;
        (((((a[0] * r + a[1]) * r + a[2]) * r + a[3]) * r + a[4]) * r + a[5]) * q / (((((b[0] * r + b[1]) * r + b[2]) * r + b[3]) * r + b[4]) * r + 1.0)
    }
}

/// Stratified wavelength samples (µm) at the spectrum's quantiles (j + ½)/M.
fn spectral_samples(spec: &Spectrum, m: usize) -> Vec<f64> {
    let ps: Vec<f64> = (0..m).map(|j| (j as f64 + 0.5) / m as f64).collect();
    match spec {
        Spectrum::Monochromatic { wl_nm } => vec![wl_nm * 1e-3],
        Spectrum::Gaussian { center_nm, fwhm_nm } => {
            let s = fwhm_nm / (2.0 * (2.0 * 2f64.ln()).sqrt());
            ps.iter().map(|p| (center_nm + s * inv_norm(*p)) * 1e-3).collect()
        }
        Spectrum::Lorentzian { center_nm, fwhm_nm } => ps.iter().map(|p| (center_nm + 0.5 * fwhm_nm * (PI * (p - 0.5)).tan()) * 1e-3).collect(),
        _ => {
            let (x, pdf) = spec.tabulate(4001);
            let cdf = crate::math::Cdf1D::new(x, pdf);
            ps.iter().map(|p| cdf.sample(*p) * 1e-3).collect()
        }
    }
}

struct Trie {
    step: Option<PStep>,
    kids: Vec<Trie>,
}

impl Trie {
    fn insert(&mut self, steps: &[PStep]) {
        if steps.is_empty() {
            return;
        }
        if let Some(k) = self.kids.iter_mut().find(|k| k.step.as_ref() == Some(&steps[0])) {
            k.insert(&steps[1..]);
        } else {
            let mut t = Trie { step: Some(steps[0].clone()), kids: vec![] };
            t.insert(&steps[1..]);
            self.kids.push(t);
        }
    }
}

/// Coherent accumulator for one detector.
///
/// Pixel irradiance = Σᵢ ∫ |Eᵢ|² (each path's own intensity, integrated exactly by binning its
/// field samples into pixels) + interference cross terms |Σ Eᵢ|² − Σ|Eᵢ|², which are evaluated
/// on a common sub-sample grid (only needed when several coherent paths reach the detector).
/// The sub-sample count is bounded, so a tightly focused beam and a wide ghost on the same
/// camera can no longer explode the work.
struct DetAcc {
    frame: crate::math::Frame,
    width: f64,
    height: f64,
    nx: usize,
    ny: usize,
    normal: Vec3,
    /// several coherent paths reach this detector → cross terms needed
    multi: bool,
    /// Σᵢ pixel-averaged |Eᵢ|² (W/mm² on the detector plane)
    self_px: Vec<f64>,
    ss: usize,
    /// per pixel: (Σᵢ Eᵢ, Σᵢ |Eᵢ|²) at ss×ss sub-samples
    cells: std::collections::HashMap<usize, (Vec<CVec3>, Vec<f64>)>,
}

/// Maximum number of interference sub-samples per detector and job.
const CROSS_BUDGET: f64 = 1.0e6;

impl DetAcc {
    fn new(d: &crate::build::DetectorDef, multi: bool) -> DetAcc {
        DetAcc { frame: d.frame, width: d.width, height: d.height, nx: d.nx, ny: d.ny, normal: d.frame.rot.col(2), multi, self_px: vec![0.0; d.nx * d.ny], ss: 0, cells: Default::default() }
    }

    /// Detector-local (x, y) of a point on the field plane, projected along the beam.
    fn project(&self, f: &Field, p: Vec3) -> Option<(f64, f64)> {
        let o = self.frame.to_local_point(p);
        let d = self.frame.to_local_dir(f.dir);
        if d.z.abs() < 1e-9 {
            return None;
        }
        let q = o + d * (-o.z / d.z);
        Some((q.x, q.y))
    }

    fn pixel(&self, x: f64, y: f64) -> Option<usize> {
        let ix = ((x / self.width + 0.5) * self.nx as f64).floor();
        let iy = ((y / self.height + 0.5) * self.ny as f64).floor();
        if ix < 0.0 || iy < 0.0 || ix >= self.nx as f64 || iy >= self.ny as f64 {
            return None;
        }
        Some(iy as usize * self.nx + ix as usize)
    }

    fn add_field(&mut self, f: &Field) {
        let (pw, ph) = (self.width / self.nx as f64, self.height / self.ny as f64);
        let px_area = pw * ph;
        let n = f.n;
        // footprint of the field grid on the detector, in pixels
        let half = [f.d[0] * (n / 2) as f64, f.d[1] * (n / 2) as f64];
        let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for sx in [-1.0, 1.0] {
            for sy in [-1.0, 1.0] {
                if let Some((x, y)) = self.project(f, f.origin + f.u[0] * (sx * half[0]) + f.u[1] * (sy * half[1])) {
                    x0 = x0.min(x);
                    x1 = x1.max(x);
                    y0 = y0.min(y);
                    y1 = y1.max(y);
                }
            }
        }
        let ix0 = (((x0 / self.width) + 0.5) * self.nx as f64).floor().max(0.0) as usize;
        let ix1 = ((((x1 / self.width) + 0.5) * self.nx as f64).ceil()).clamp(0.0, self.nx as f64) as usize;
        let iy0 = (((y0 / self.height) + 0.5) * self.ny as f64).floor().max(0.0) as usize;
        let iy1 = ((((y1 / self.height) + 0.5) * self.ny as f64).ceil()).clamp(0.0, self.ny as f64) as usize;
        if ix0 >= ix1 || iy0 >= iy1 {
            return;
        }
        let cos2 = f.dir.dot(self.normal).abs();

        // ---- own intensity of this path ----
        if f.d[0] <= 0.5 * pw && f.d[1] <= 0.5 * ph {
            // field finer than the pixels: bin the samples (exact power per pixel)
            let da = f.d[0] * f.d[1];
            for iy in 0..n {
                for ix in 0..n {
                    let k = iy * n + ix;
                    let i2 = f.e[0][k].norm_sqr() + f.e[1][k].norm_sqr();
                    if i2 == 0.0 {
                        continue;
                    }
                    let p = f.origin + f.u[0] * f.coord(ix, 0) + f.u[1] * f.coord(iy, 1);
                    if let Some((x, y)) = self.project(f, p) {
                        if let Some(px) = self.pixel(x, y) {
                            // power crossing the detector = |E|²·dA (beam-normal plane)
                            self.self_px[px] += i2 * da / px_area;
                        }
                    }
                }
            }
        } else {
            // field coarser than the pixels: sample at pixel centres (2×2 for robustness)
            let ss = 2;
            for iy in iy0..iy1 {
                for ix in ix0..ix1 {
                    let mut acc = 0.0;
                    for sy in 0..ss {
                        for sx in 0..ss {
                            let x = ((ix as f64 + (sx as f64 + 0.5) / ss as f64) / self.nx as f64 - 0.5) * self.width;
                            let y = ((iy as f64 + (sy as f64 + 0.5) / ss as f64) / self.ny as f64 - 0.5) * self.height;
                            acc += field_at(f, self.frame.to_world_point(Vec3::new(x, y, 0.0))).norm2();
                        }
                    }
                    self.self_px[iy * self.nx + ix] += acc / (ss * ss) as f64 * cos2;
                }
            }
        }

        // ---- interference cross terms (common sub-sample grid) ----
        if !self.multi {
            return;
        }
        if self.ss == 0 {
            let dmin = f.d[0].min(f.d[1]).max(1e-12);
            let want = (pw.max(ph) / dmin).ceil().max(1.0) as usize;
            let cap = ((CROSS_BUDGET / (self.nx * self.ny) as f64).sqrt().floor() as usize).max(1);
            self.ss = want.min(cap).clamp(1, 16);
        }
        let ss = self.ss;
        let cf = c(cos2.sqrt(), 0.0);
        for iy in iy0..iy1 {
            for ix in ix0..ix1 {
                let cell = self.cells.entry(iy * self.nx + ix).or_insert_with(|| (vec![CVec3::default(); ss * ss], vec![0.0; ss * ss]));
                for sy in 0..ss {
                    for sx in 0..ss {
                        let x = ((ix as f64 + (sx as f64 + 0.5) / ss as f64) / self.nx as f64 - 0.5) * self.width;
                        let y = ((iy as f64 + (sy as f64 + 0.5) / ss as f64) / self.ny as f64 - 0.5) * self.height;
                        let e = field_at(f, self.frame.to_world_point(Vec3::new(x, y, 0.0))).scale(cf);
                        let k = sy * ss + sx;
                        cell.0[k] = cell.0[k].add(&e);
                        cell.1[k] += e.norm2();
                    }
                }
            }
        }
    }

    fn irradiance(&self) -> Vec<f64> {
        let mut v = self.self_px.clone();
        for (k, (sum, own)) in &self.cells {
            let cross: f64 = sum.iter().zip(own).map(|(e, o)| e.norm2() - o).sum::<f64>() / sum.len() as f64;
            v[*k] = (v[*k] + cross).max(0.0);
        }
        v
    }
}

#[allow(clippy::too_many_arguments)]
fn walk(world: &World, node: &Trie, mut f: Field, ff: &Ffts, dets: &mut [Option<DetAcc>], warn: &mut Vec<String>, alias: &mut f64, cancel: &(dyn Fn() -> bool + Sync)) {
    if cancel() {
        return;
    }
    if let Some(step) = &node.step {
        match step {
            PStep::Element { elem, hits, entry, d_in, exit, d_out, delta_in } => {
                let entry_plane = *entry - *d_in * *delta_in;
                propagate_to(&mut f, entry_plane, ff);
                match element_step(world, &f, *elem, hits, *exit, *d_out, warn) {
                    Some(nf) => {
                        f = nf;
                        // depletion of this beam by frequency conversion in the crystal
                        if let Some(m) = world.conversions.iter().filter(|c| c.crystal == *elem).flat_map(|c| c.maps.iter()).find(|m| m.source == f.src) {
                            let s = c(m.mean.sqrt(), 0.0);
                            for comp in 0..2 {
                                f.e[comp].iter_mut().for_each(|z| *z *= s);
                            }
                        }
                    }
                    None => return,
                }
            }
            PStep::Aperture { surf, at } => {
                propagate_to(&mut f, *at, ff);
                aperture_step(world, &mut f, *surf, ff);
            }
            PStep::Probe { det, at } | PStep::Detector { det, at } => {
                propagate_to(&mut f, *at, ff);
                if let Some(acc) = dets[*det].as_mut() {
                    // irradiance on the detector plane ∝ |E|²·|cos θ| (beam vs detector normal)
                    acc.add_field(&f);
                }
                *alias = alias.max(f.aliasing);
                if matches!(step, PStep::Detector { .. }) {
                    return;
                }
            }
        }
    }
    let n = node.kids.len();
    for (i, k) in node.kids.iter().enumerate() {
        if i + 1 == n {
            walk(world, k, f, ff, dets, warn, alias, cancel);
            return;
        }
        walk(world, k, f.clone(), ff, dets, warn, alias, cancel);
    }
}

#[allow(clippy::too_many_arguments)]
fn initial_field(src: &SourceDef, si: usize, wl_um: f64, n_amb: f64, n: usize, fill: f64, tilt: [f64; 2], pol: [C64; 2]) -> Field {
    let SourceGeom::Laser { waist, waist_z, .. } = &src.geom else { unreachable!() };
    let lam0 = wl_um * 1e-3;
    let lam = lam0 / n_amb;
    let k = 2.0 * PI / lam;
    let mut pilot = [Pilot { z: 0.0, zr: 1.0, w0: 1.0 }; 2];
    let mut d = [0.0; 2];
    for a in 0..2 {
        pilot[a] = Pilot { z: -waist_z[a], zr: PI * waist[a] * waist[a] / lam, w0: waist[a] };
        let w = pilot[a].w(lam);
        let shift = (waist_z[a] * tilt[a]).abs();
        d[a] = fill * 2.0 * (w + shift) / n as f64;
    }
    let rref = [pilot[0].ref_radius(), pilot[1].ref_radius()];
    let inv = |r: f64| if r.is_finite() { 1.0 / r } else { 0.0 };
    let mut e = vec![c(0.0, 0.0); n * n];
    let q = [pilot[0].q(), pilot[1].q()];
    for iy in 0..n {
        for ix in 0..n {
            let mut v = c(1.0, 0.0);
            for (a, idx) in [(0usize, ix), (1usize, iy)] {
                let x = (idx as f64 - (n / 2) as f64) * d[a];
                let xc = -waist_z[a] * tilt[a];
                let xr = x - xc;
                // Gaussian at this plane, tilted by tilt[a] about the waist; stored relative to rref
                v *= (c(0.0, PI / lam) * xr * xr / q[a] + c(0.0, k * tilt[a] * x - PI / lam * x * x * inv(rref[a]))).exp();
            }
            e[iy * n + ix] = v;
        }
    }
    let p: f64 = e.iter().map(|z| z.norm_sqr()).sum::<f64>() * d[0] * d[1];
    let s = (src.power / p).sqrt();
    let u = [src.frame.rot.col(0), src.frame.rot.col(1)];
    Field {
        n,
        d,
        e: [e.iter().map(|z| z * s * pol[0]).collect(), e.iter().map(|z| z * s * pol[1]).collect()],
        rref,
        pilot,
        lam,
        lam0,
        n_med: n_amb,
        origin: src.frame.origin,
        dir: src.frame.rot.col(2),
        u,
        opl: 0.0,
        aliasing: 0.0,
        p_src: src.power,
        src: si,
    }
}

pub fn run(world: &World, scene: &Scene, escape_len: f64, cancel: &(dyn Fn() -> bool + Sync)) -> WaveReport {
    let t0 = Instant::now();
    let ws: &WaveSettings = &scene.settings.wave;
    let mut report = WaveReport { grid: ws.grid, ..Default::default() };
    if !ws.enabled {
        return report;
    }
    let n = ws.grid.clamp(64, 4096).next_power_of_two();
    report.grid = n;
    let mut planner = FftPlanner::<f64>::new();
    let ff = Ffts { fwd: planner.plan_fft_forward(n), inv: planner.plan_fft_inverse(n) };
    let ndet = world.detectors.len();
    let mut total: Vec<Option<Vec<f64>>> = vec![None; ndet];
    let mut det_paths = vec![0usize; ndet];

    for (si, src) in world.sources.iter().enumerate() {
        let SourceGeom::Laser { m2, .. } = &src.geom else { continue };
        let wl0 = src.mean_wl_um;
        let n_amb = world.media[AMBIENT].mat.index(wl0).re;
        // ---- enumerate paths at the mean wavelength ----
        let jones = src.jones.unwrap_or([c(1.0, 0.0), c(0.0, 0.0)]);
        let ex = src.frame.rot.col(0);
        let ey = src.frame.rot.col(1);
        let chief = Ray {
            pos: src.frame.origin,
            dir: src.frame.rot.col(2),
            wl: wl0,
            e: CVec3::real_times(ex, jones[0]).add(&CVec3::real_times(ey, jones[1])).normalized(),
            power: 1.0,
            launch_power: 1.0,
            opl: 0.0,
            medium: AMBIENT,
            depth: 0,
            order: 0,
            source: si as u16,
            record: false,
            kvec: None,
        };
        let mut ex_ = Explorer { world, min_power: ws.min_path_power, paths: vec![], nodes: 0, escape_len };
        ex_.explore(chief, vec![], vec![]);
        if ex_.nodes > 20000 {
            report.warnings.push(format!("{}: path enumeration truncated (too many branches); raise the minimum path power", src.id));
        }
        let mut paths: Vec<Path> = ex_
            .paths
            .into_iter()
            .map(|(raw, p, opl)| {
                let steps = group(world, src.frame.origin, &raw);
                let descr = steps
                    .iter()
                    .map(|s| match s {
                        PStep::Element { elem, hits, .. } => {
                            let nm = &world.elements[world.elem_of[*elem].unwrap()].name;
                            let b: String = hits.iter().map(|h| match h.1 { Br::R => "R".to_string(), Br::T => "T".into(), Br::Order(m) => format!("m{m}"), Br::Pass => "·".into() }).collect();
                            format!("{nm}[{b}]")
                        }
                        PStep::Aperture { surf, .. } => format!("{}", world.surface_name(*surf)),
                        PStep::Probe { det, .. } => format!("probe {}", world.detectors[*det].id),
                        PStep::Detector { det, .. } => format!("→ {}", world.detectors[*det].id),
                    })
                    .collect::<Vec<_>>()
                    .join(" › ");
                Path { steps, power: p, opl_at_det: opl, descr }
            })
            .collect();
        // only paths that reach a detector with wave optics enabled
        paths.retain(|p| p.steps.iter().any(|s| matches!(s, PStep::Probe { det, .. } | PStep::Detector { det, .. } if world.detectors[*det].wave)));
        paths.sort_by(|a, b| b.power.total_cmp(&a.power));
        if paths.len() > ws.max_paths {
            report.warnings.push(format!("{}: {} beam paths found, only the {} strongest are propagated coherently", src.id, paths.len(), ws.max_paths));
            paths.truncate(ws.max_paths);
        }
        if paths.is_empty() {
            continue;
        }
        for p in &paths {
            report.paths.push(WavePath { source_id: src.id.clone(), description: p.descr.clone(), power_fraction: p.power });
            let mut seen = vec![];
            for s in &p.steps {
                if let PStep::Probe { det, .. } | PStep::Detector { det, .. } = s {
                    if !seen.contains(det) {
                        det_paths[*det] += 1;
                        seen.push(*det);
                    }
                }
            }
        }
        let mut aberr: std::collections::BTreeMap<String, usize> = Default::default();
        let mut weak_aberr: f64 = 0.0;
        let mut alias_max: f64 = 0.0;
        // ---- coherence groups ----
        // Paths whose optical path difference at a shared detector exceeds 3 coherence lengths
        // cannot interfere (|γ| ≈ 0): they are added incoherently instead of being resolved by
        // spectral sampling. Union-find over "can interfere somewhere".
        let lc = src.spectrum.coherence_length_mm();
        let np = paths.len();
        let mut parent: Vec<usize> = (0..np).collect();
        fn root(p: &mut [usize], i: usize) -> usize {
            let mut r = i;
            while p[r] != r {
                r = p[r];
            }
            p[i] = r;
            r
        }
        for i in 0..np {
            for j in i + 1..np {
                let linked = paths[i].opl_at_det.iter().any(|(d, oi)| {
                    paths[j].opl_at_det.iter().any(|(e, oj)| d == e && lc.is_none_or(|l| (oi - oj).abs() < 3.0 * l))
                });
                if linked {
                    let (a, b) = (root(&mut parent, i), root(&mut parent, j));
                    parent[a] = b;
                }
            }
        }
        let mut groups: Vec<Vec<usize>> = vec![];
        let mut gid = vec![usize::MAX; np];
        for i in 0..np {
            let r = root(&mut parent, i);
            if gid[r] == usize::MAX {
                gid[r] = groups.len();
                groups.push(vec![]);
            }
            groups[gid[r]].push(i);
        }
        let partial = m2.iter().any(|m| *m > 1.02);
        let unpolarized = src.jones.is_none();
        // per group: number of jobs; each job draws one wavelength quantile and one coherent
        // realisation (tilt, polarisation) — joint sampling of two incoherent averages
        let mut plan: Vec<(Vec<usize>, usize, bool)> = vec![]; // (paths, jobs, spectral)
        for g in &groups {
            let mut dopl: f64 = 0.0;
            for d in 0..ndet {
                let v: Vec<f64> = g.iter().flat_map(|&i| paths[i].opl_at_det.iter().filter(|x| x.0 == d).map(|x| x.1)).collect();
                if v.len() > 1 {
                    dopl = dopl.max(v.iter().cloned().fold(f64::MIN, f64::max) - v.iter().cloned().fold(f64::MAX, f64::min));
                }
            }
            let m_wl = if ws.wavelengths > 0 {
                ws.wavelengths
            } else {
                match lc {
                    None => 1,
                    Some(l) if dopl < 0.02 * l => 1,
                    Some(l) => ((6.0 * dopl / l).ceil() as usize).clamp(4, 32),
                }
            };
            let mut jobs = m_wl.max(if partial { ws.realizations.max(2) } else { 1 });
            if unpolarized && jobs % 2 == 1 {
                jobs += 1;
            }
            plan.push((g.clone(), jobs, m_wl > 1));
        }
        // work budget: ≈ (jobs × paths) field propagations
        const BUDGET: usize = 1200;
        let work: usize = plan.iter().map(|p| p.1 * p.0.len()).sum();
        if work > BUDGET {
            let f = BUDGET as f64 / work as f64;
            for p in plan.iter_mut() {
                let min = if unpolarized { 2 } else { 1 };
                let mut j = ((p.1 as f64 * f).floor() as usize).max(min);
                if unpolarized && j % 2 == 1 {
                    j += 1;
                }
                p.1 = j;
            }
            report.warnings.push(format!(
                "{}: coherent sampling reduced to stay interactive ({} → {} field propagations); set λ samples / M² realisations explicitly in Settings for more averaging",
                src.id,
                work,
                plan.iter().map(|p| p.1 * p.0.len()).sum::<usize>()
            ));
        }
        if plan.len() > 1 {
            report.warnings.push(format!("{}: {} groups of beam paths are mutually incoherent (path differences > 3 coherence lengths) and add in intensity", src.id, plan.len()));
        }
        let SourceGeom::Laser { waist, .. } = &src.geom else { unreachable!() };
        for (gi, (members, njobs, spectral)) in plan.iter().enumerate() {
            let wls = if *spectral { spectral_samples(&src.spectrum, *njobs) } else { vec![wl0; *njobs] };
            report.wavelength_samples = report.wavelength_samples.max(if *spectral { *njobs } else { 1 });
            report.realizations = report.realizations.max(*njobs);
            let mut trie = Trie { step: None, kids: vec![] };
            for &i in members {
                trie.insert(&paths[i].steps);
            }
            let weight = 1.0 / *njobs as f64;
            let results: Vec<Option<(Vec<Option<Vec<f64>>>, Vec<String>, f64)>> = (0..*njobs)
                .into_par_iter()
                .map(|k| {
                    if cancel() {
                        return None;
                    }
                    let wl = wls[k];
                    let lam = wl * 1e-3 / n_amb;
                    let mut rng = Rng::new(scene.settings.seed ^ 0x5EED, ((si * 1000 + gi) * 100_000 + k) as u64);
                    let mut tilt = [0.0; 2];
                    if partial {
                        for a in 0..2 {
                            // GSM: M² = √(1 + w₀²/σ_g²) → σ_g = w₀/√((M²)² − 1); tilt σ_α = 1/(k σ_g)
                            let sg = waist[a] / (m2[a].powi(2) - 1.0).max(1e-12).sqrt();
                            tilt[a] = rng.normal() * lam / (2.0 * PI * sg);
                        }
                    }
                    let pol = match src.jones {
                        Some(j) => j,
                        None => if k % 2 == 0 { [c(1.0, 0.0), c(0.0, 0.0)] } else { [c(0.0, 0.0), c(1.0, 0.0)] },
                    };
                    // fill: grid width / beam diameter. Auto balances samples per beam radius in
                    // the near field (N/2f) and in the far field (2f/π): f = √(πN)/2.
                    let fill = if ws.fill > 0.0 { ws.fill } else { (PI * n as f64).sqrt() / 2.0 };
                    let f = initial_field(src, si, wl, n_amb, n, fill, tilt, pol);
                    let mut dets: Vec<Option<DetAcc>> = world
                        .detectors
                        .iter()
                        .enumerate()
                        .map(|(di, d)| {
                            if det_paths[di] == 0 {
                                return None;
                            }
                            let reaching = members.iter().filter(|&&i| paths[i].opl_at_det.iter().any(|x| x.0 == di)).count();
                            if reaching == 0 {
                                return None;
                            }
                            Some(DetAcc::new(d, reaching > 1))
                        })
                        .collect();
                    let mut warn = vec![];
                    let mut alias = 0.0;
                    walk(world, &trie, f, &ff, &mut dets, &mut warn, &mut alias, cancel);
                    Some((dets.into_iter().map(|d| d.map(|a| a.irradiance())).collect(), warn, alias))
                })
                .collect();
            if cancel() {
                report.cancelled = true;
                return report;
            }
            let results: Vec<_> = results.into_iter().flatten().collect();
            let alias = results.iter().map(|r| r.2).fold(0.0, f64::max);
            alias_max = alias_max.max(alias);
            for (out, warn, _) in results {
                for w in warn {
                    let t: Vec<&str> = w.split('\t').collect();
                    if t.len() == 4 && t[0] == "ABERR" {
                        let (n_req, frac): (usize, f64) = (t[2].parse().unwrap_or(0), t[3].parse().unwrap_or(0.0));
                        if frac >= 0.01 {
                            let e = aberr.entry(t[1].to_string()).or_insert(0);
                            *e = (*e).max(n_req);
                        } else {
                            weak_aberr = weak_aberr.max(frac);
                        }
                    } else if !report.warnings.contains(&w) {
                        report.warnings.push(w);
                    }
                }
                for (d, v) in out.into_iter().enumerate() {
                    if let Some(v) = v {
                        let t = total[d].get_or_insert_with(|| vec![0.0; v.len()]);
                        t.iter_mut().zip(&v).for_each(|(a, b)| *a += b * weight);
                    }
                }
            }
        }
        for (name, n_req) in &aberr {
            report.warnings.push(format!(
                "{}: the wavefront after {} is strongly aberrated; with the current grid ({}²) coherent results near its focus are approximate — use a field grid of ≥ {} (Settings) for ≈1 % accuracy",
                src.id, name, n, n_req
            ));
        }
        if weak_aberr > 0.0 {
            report.warnings.push(format!(
                "{}: some weak ghost paths (≤ {:.2} % of the power each) are under-sampled on the {}² grid; only their small contribution is approximate",
                src.id, weak_aberr * 100.0, n
            ));
        }
        if alias_max > 0.005 {
            report.warnings.push(format!(
                "{}: ≈{:.1} % of the source power reached the edge of the field grid (aliasing / truncation); increase the wave grid size",
                src.id, alias_max * 100.0
            ));
        }
    }

    for (di, d) in world.detectors.iter().enumerate() {
        let Some(irr) = &total[di] else { continue };
        // obliquity: irradiance on the detector plane ∝ |E|² cos θ (beam vs detector normal)
        let px_area = (d.width / d.nx as f64) * (d.height / d.ny as f64);
        let (mut p, mut sx, mut sy, mut sxx, mut syy, mut peak) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0f64);
        for iy in 0..d.ny {
            for ix in 0..d.nx {
                let v = irr[iy * d.nx + ix];
                let x = ((ix as f64 + 0.5) / d.nx as f64 - 0.5) * d.width;
                let y = ((iy as f64 + 0.5) / d.ny as f64 - 0.5) * d.height;
                p += v;
                sx += v * x;
                sy += v * y;
                sxx += v * x * x;
                syy += v * y * y;
                peak = peak.max(v);
            }
        }
        let (cx, cy) = if p > 0.0 { (sx / p, sy / p) } else { (0.0, 0.0) };
        let (vx, vy) = if p > 0.0 { ((sxx / p - cx * cx).max(0.0), (syy / p - cy * cy).max(0.0)) } else { (0.0, 0.0) };
        report.detectors.push(WaveDetector {
            id: d.id.clone(),
            irradiance: irr.clone(),
            power_w: p * px_area,
            peak_irradiance_w_mm2: peak,
            centroid_mm: [cx, cy],
            w_2sigma_mm: [2.0 * vx.sqrt(), 2.0 * vy.sqrt()],
            paths: det_paths[di],
        });
    }
    report.elapsed_ms = t0.elapsed().as_secs_f64() * 1e3;
    report
}
