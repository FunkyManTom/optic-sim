//! Beam tubes (beam guards): radially symmetric, perfectly absorbing pipes that follow a path
//! of straight sections and circular bends.
//!
//! The path starts at the element origin heading along local +z. A frame (t, u, v) is carried
//! along the centreline by parallel transport, so a bend's `toward_deg` is measured in the
//! current cross-section from u (which starts as local +x) toward v (starts as local +y):
//! 0° bends toward local +x, 90° toward local +y.
//!
//! The wall (inner bore, outer skin and the two annular end faces) is tessellated into a closed
//! triangle mesh. Facets are inscribed in the true surfaces; the tessellation is chosen so the
//! largest deviation (chord sagitta) stays below `tolerance_mm` — around the circumference and
//! along each bend.
//!
//! A bend of radius 0 is a mitred corner (two straight tubes meeting at the bisecting plane), the
//! usual beam-guard elbow that houses a fold mirror.

use crate::math::Vec3;
use crate::scene::TubeSegment;

/// Point on the centreline with its transported cross-section axes.
#[derive(Clone, Copy, Debug)]
pub struct Station {
    pub c: Vec3,
    pub t: Vec3,
    pub u: Vec3,
    pub v: Vec3,
    /// Arc length from the tube entrance (mm).
    pub s: f64,
}

/// Rodrigues rotation of `x` about unit axis `k` by angle `a`.
fn rot(x: Vec3, k: Vec3, a: f64) -> Vec3 {
    let (s, c) = a.sin_cos();
    x * c + k.cross(x) * s + k * (k.dot(x) * (1.0 - c))
}

/// Number of chords so that a circle of radius `r` spanning `angle` deviates ≤ `tol`.
fn chords(r: f64, angle: f64, tol: f64, min: usize) -> usize {
    let tol = tol.clamp(1e-6, r);
    let step = 2.0 * (1.0 - tol / r).clamp(-1.0, 1.0).acos(); // max angle per chord
    ((angle.abs() / step).ceil() as usize).max(min)
}

pub fn validate(inner_d: f64, wall: f64, segs: &[TubeSegment]) -> Result<(), String> {
    if !(inner_d > 0.0) {
        return Err("tube inner diameter must be > 0".into());
    }
    if !(wall > 0.0) {
        return Err("tube wall thickness must be > 0".into());
    }
    if segs.is_empty() {
        return Err("tube has no segments".into());
    }
    let ro = inner_d / 2.0 + wall;
    // half the axial extent of a mitre joint (its elliptical ring reaches ±ro·tan(θ/2) along the axis)
    let reach = |i: usize| match segs.get(i) {
        Some(TubeSegment::Bend { radius_mm, angle_deg, .. }) if *radius_mm == 0.0 => ro * (angle_deg.abs().to_radians() / 2.0).tan(),
        _ => 0.0,
    };
    for (i, s) in segs.iter().enumerate() {
        match s {
            TubeSegment::Straight { length_mm } => {
                if !(*length_mm > 0.0) {
                    return Err(format!("tube segment {}: length must be > 0", i + 1));
                }
                let need = (if i > 0 { reach(i - 1) } else { 0.0 }) + reach(i + 1);
                if *length_mm <= need {
                    return Err(format!("tube segment {}: {length_mm} mm is too short for the adjacent mitred corner(s), which need more than {need:.2} mm", i + 1));
                }
            }
            TubeSegment::Bend { radius_mm, angle_deg, .. } => {
                if *radius_mm == 0.0 {
                    if !(angle_deg.abs() > 0.0 && angle_deg.abs() <= 150.0) {
                        return Err(format!("tube segment {}: mitred corner angle must be in (0, 150]°", i + 1));
                    }
                    let straight = |j: Option<usize>| j.and_then(|j| segs.get(j)).is_some_and(|g| matches!(g, TubeSegment::Straight { .. }));
                    if (i > 0 && !straight(Some(i - 1))) || (i + 1 < segs.len() && !straight(Some(i + 1))) {
                        return Err(format!("tube segment {}: a mitred corner must sit between straight sections", i + 1));
                    }
                    continue;
                }
                if !(*radius_mm > ro) {
                    return Err(format!("tube segment {}: bend radius {radius_mm} mm must exceed the outer radius {ro} mm (the wall would fold over itself); use radius 0 for a mitred corner", i + 1));
                }
                if !(angle_deg.abs() > 0.0 && angle_deg.abs() <= 180.0) {
                    return Err(format!("tube segment {}: bend angle must be in (0, 180]°", i + 1));
                }
            }
        }
    }
    Ok(())
}

/// Refuse tessellations that would not fit in memory (e.g. an enormous bend radius at a µm
/// tolerance): estimated triangles = rings × chords around, 4 per quad.
pub fn check_budget(inner_d: f64, wall: f64, segs: &[TubeSegment], tol: f64) -> Result<(), String> {
    const MAX_TRIANGLES: f64 = 4.0e6;
    if !(tol > 0.0 && tol.is_finite()) {
        return Err(format!("tube tolerance must be > 0 (got {tol})"));
    }
    let ro = inner_d / 2.0 + wall;
    let around = chords(ro, 2.0 * std::f64::consts::PI, tol, 12).min(4096) as f64;
    let mut rings = 2.0 * segs.len() as f64;
    for s in segs {
        if let TubeSegment::Bend { radius_mm, angle_deg, .. } = *s {
            if radius_mm > 0.0 {
                let tol_c = tol.clamp(1e-6, radius_mm + ro);
                let step = 2.0 * (1.0 - tol_c / (radius_mm + ro)).clamp(-1.0, 1.0).acos();
                rings += angle_deg.abs().to_radians() / step.max(1e-300);
            }
        }
    }
    let tris = rings * around * 4.0;
    if !(tris <= MAX_TRIANGLES) {
        return Err(format!("tube wall would need ≈{tris:.1e} triangles at {tol} mm tolerance (limit {MAX_TRIANGLES:.0e}); raise the tolerance or reduce the bend radius"));
    }
    Ok(())
}

/// Centreline stations: segment ends plus intermediate points on bends (spaced for `tol` at
/// radius `bend_r + ro`, the outer side of the bend, where chords deviate most). A mitred corner
/// (radius 0) turns the frame in place and adds no station.
pub fn stations(segs: &[TubeSegment], ro: f64, tol: f64) -> Vec<Station> {
    let mut st = START;
    let mut out = vec![st];
    for seg in segs {
        match *seg {
            TubeSegment::Straight { length_mm } => {
                st.c = st.c + st.t * length_mm;
                st.s += length_mm;
                out.push(st);
            }
            TubeSegment::Bend { radius_mm, angle_deg, toward_deg } if radius_mm == 0.0 => {
                let (_, k) = bend_axis(&st, 0.0, toward_deg);
                st = rotated(&st, st.c, k, angle_deg.abs().to_radians(), 0.0);
            }
            TubeSegment::Bend { radius_mm, angle_deg, toward_deg } => {
                let (centre, k) = bend_axis(&st, radius_mm, toward_deg);
                let total = angle_deg.abs().to_radians();
                let steps = chords(radius_mm + ro, total, tol, 2);
                let s0 = st;
                for i in 1..=steps {
                    st = rotated(&s0, centre, k, total * i as f64 / steps as f64, radius_mm);
                    out.push(st);
                }
            }
        }
    }
    out
}

const START: Station = Station { c: Vec3::ZERO, t: Vec3 { x: 0.0, y: 0.0, z: 1.0 }, u: Vec3 { x: 1.0, y: 0.0, z: 0.0 }, v: Vec3 { x: 0.0, y: 1.0, z: 0.0 }, s: 0.0 };

/// Bend centre and rotation axis for a bend starting at `st`.
fn bend_axis(st: &Station, radius: f64, toward_deg: f64) -> (Vec3, Vec3) {
    let a = toward_deg.to_radians();
    let n = (st.u * a.cos() + st.v * a.sin()).normalize(); // toward the bend centre
    (st.c + n * radius, st.t.cross(n).normalize())
}

/// Station `s0` carried `ang` rad around the bend (parallel transport of u, v).
fn rotated(s0: &Station, centre: Vec3, k: Vec3, ang: f64, radius: f64) -> Station {
    Station { c: centre + rot(s0.c - centre, k, ang), t: rot(s0.t, k, ang), u: rot(s0.u, k, ang), v: rot(s0.v, k, ang), s: s0.s + radius * ang }
}

/// Closed wall mesh in element-local coordinates.
///
/// Rings are built from explicit unit offsets (one per wall generator). Smooth bends rotate the
/// offsets with the frame; a mitred corner reflects them in the mitre plane (on the cross-section
/// this equals the frame rotation), so the generators of both tubes meet at the same points of
/// the shared elliptical joint and the mesh stays watertight.
pub fn triangles(inner_d: f64, wall: f64, segs: &[TubeSegment], tol: f64) -> Vec<[Vec3; 3]> {
    let ri = inner_d / 2.0;
    let ro = ri + wall;
    let na = chords(ro, 2.0 * std::f64::consts::PI, tol, 12).min(4096);
    let mut offs: Vec<Vec3> = (0..na)
        .map(|j| {
            let p = 2.0 * std::f64::consts::PI * j as f64 / na as f64;
            Vec3::new(p.cos(), p.sin(), 0.0)
        })
        .collect();
    let ring = |c: Vec3, offs: &[Vec3], r: f64| -> Vec<Vec3> { offs.iter().map(|o| c + *o * r).collect() };
    let mut st = START;
    let mut inner = vec![ring(st.c, &offs, ri)];
    let mut outer = vec![ring(st.c, &offs, ro)];
    for seg in segs {
        match *seg {
            TubeSegment::Straight { length_mm } => {
                st.c = st.c + st.t * length_mm;
                st.s += length_mm;
                inner.push(ring(st.c, &offs, ri));
                outer.push(ring(st.c, &offs, ro));
            }
            TubeSegment::Bend { radius_mm, angle_deg, toward_deg } if radius_mm == 0.0 => {
                let (_, k) = bend_axis(&st, 0.0, toward_deg);
                let t_in = st.t;
                st = rotated(&st, st.c, k, angle_deg.abs().to_radians(), 0.0);
                let m = (t_in + st.t).normalize(); // mitre-plane normal (bisector; the tubes lie on either side)
                // move the corner ring onto the mitre plane along the incoming generators
                let proj = |r: f64| -> Vec<Vec3> { offs.iter().map(|o| st.c + *o * r - t_in * (r * o.dot(m) / t_in.dot(m))).collect() };
                *inner.last_mut().unwrap() = proj(ri);
                *outer.last_mut().unwrap() = proj(ro);
                for o in offs.iter_mut() {
                    *o = *o - m * (2.0 * o.dot(m));
                }
            }
            TubeSegment::Bend { radius_mm, angle_deg, toward_deg } => {
                let (centre, k) = bend_axis(&st, radius_mm, toward_deg);
                let total = angle_deg.abs().to_radians();
                let steps = chords(radius_mm + ro, total, tol, 2);
                let (s0, offs0) = (st, offs.clone());
                for i in 1..=steps {
                    let ang = total * i as f64 / steps as f64;
                    st = rotated(&s0, centre, k, ang, radius_mm);
                    offs = offs0.iter().map(|o| rot(*o, k, ang)).collect();
                    inner.push(ring(st.c, &offs, ri));
                    outer.push(ring(st.c, &offs, ro));
                }
            }
        }
    }
    let mut tris = Vec::with_capacity(4 * na * inner.len());
    let quad = |tris: &mut Vec<[Vec3; 3]>, a: Vec3, b: Vec3, c: Vec3, d: Vec3| {
        tris.push([a, b, c]);
        tris.push([a, c, d]);
    };
    for k in 0..inner.len() - 1 {
        for j in 0..na {
            let j2 = (j + 1) % na;
            quad(&mut tris, inner[k][j], inner[k + 1][j], inner[k + 1][j2], inner[k][j2]);
            quad(&mut tris, outer[k][j], outer[k][j2], outer[k + 1][j2], outer[k + 1][j]);
        }
    }
    let last = inner.len() - 1;
    for j in 0..na {
        let j2 = (j + 1) % na;
        quad(&mut tris, inner[0][j], inner[0][j2], outer[0][j2], outer[0][j]);
        quad(&mut tris, inner[last][j], outer[last][j], outer[last][j2], inner[last][j2]);
    }
    tris
}

/// Exact description of one centreline piece, for locating wall points.
#[derive(Clone, Copy, Debug)]
pub enum Piece {
    Straight { start: Station, len: f64 },
    /// Arc about `centre`, axis `k`, radius `r`, through `angle` rad from `start`.
    Bend { start: Station, centre: Vec3, k: Vec3, r: f64, angle: f64 },
}

pub fn pieces(segs: &[TubeSegment]) -> Vec<Piece> {
    let mut st = START;
    let mut out = vec![];
    for seg in segs {
        match *seg {
            TubeSegment::Straight { length_mm } => {
                out.push(Piece::Straight { start: st, len: length_mm });
                st.c = st.c + st.t * length_mm;
                st.s += length_mm;
            }
            TubeSegment::Bend { radius_mm, angle_deg, toward_deg } if radius_mm == 0.0 => {
                let (_, k) = bend_axis(&st, 0.0, toward_deg);
                st = rotated(&st, st.c, k, angle_deg.abs().to_radians(), 0.0);
            }
            TubeSegment::Bend { radius_mm, angle_deg, toward_deg } => {
                let (centre, k) = bend_axis(&st, radius_mm, toward_deg);
                let angle = angle_deg.abs().to_radians();
                out.push(Piece::Bend { start: st, centre, k, r: radius_mm, angle });
                st = rotated(&st, centre, k, angle, radius_mm);
            }
        }
    }
    out
}

/// Wall coordinates of a local point: (arc length s, azimuth φ ∈ [0, 2π) from u toward v,
/// distance r from the centreline, area stretch factor). The wall area element is
/// dA = r dφ ds · stretch, with stretch = 1 + (ρ·ê)/R on a bend (ê: unit vector from the bend
/// centre to the centreline) and 1 on straight sections. Exact for the true (untessellated) tube.
pub fn locate(pcs: &[Piece], p: Vec3) -> (f64, f64, f64, f64) {
    // choose the piece whose axial range contains the point (least overshoot past its ends),
    // then the nearest centreline — at a mitre both legs' clamped ends coincide
    let mut best = ((f64::MAX, f64::MAX), (0.0, 0.0, 0.0, 1.0));
    for pc in pcs {
        let (c, t, u, v, s, bend, over): (Vec3, Vec3, Vec3, Vec3, f64, Option<(Vec3, f64)>, f64) = match *pc {
            Piece::Straight { start, len } => {
                // unclamped axial position: a mitred end extends ±ro·tan(θ/2) past the corner
                let f0 = (p - start.c).dot(start.t);
                let over = (f0 - f0.clamp(0.0, len)).abs();
                (start.c + start.t * f0, start.t, start.u, start.v, start.s + f0, None, over)
            }
            Piece::Bend { start, centre, k, r, angle } => {
                let e0 = (start.c - centre) / r;
                let q = p - centre;
                let qp = q - k * k.dot(q);
                let mut a = qp.dot(start.t).atan2(qp.dot(e0));
                if a < -(2.0 * std::f64::consts::PI - angle) / 2.0 {
                    a += 2.0 * std::f64::consts::PI; // nearer the far end than the start
                }
                let a0 = a;
                let a = a.clamp(0.0, angle);
                let e = rot(e0, k, a);
                (centre + e * r, rot(start.t, k, a), rot(start.u, k, a), rot(start.v, k, a), start.s + r * a, Some((e, r)), r * (a0 - a).abs())
            }
        };
        let full = p - c;
        let key = ((over * 1e6).round(), full.norm2());
        if key < best.0 {
            let off = full - t * full.dot(t);
            let phi = off.dot(v).atan2(off.dot(u)).rem_euclid(2.0 * std::f64::consts::PI);
            let stretch = bend.map_or(1.0, |(e, rb)| (1.0 + e.dot(off) / rb).max(1e-6));
            best = (key, (s, phi, off.norm(), stretch));
        }
    }
    best.1
}
