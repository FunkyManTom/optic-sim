//! Paraxial cardinal points of single elements (for display on the table and in the inspector).
//!
//! For each element a chief ray along its optical axis (local +z) and a parallel marginal ray
//! at small height h are traced through the element's own exact surfaces, following the
//! dominant branch at each interface (transmission through lenses, reflection at mirrors).
//! The outgoing marginal ray crosses the outgoing chief ray at the back focal point F′; the
//! effective focal length is f = h / tan α (α = angle between the outgoing rays), the back
//! focal length is the distance from the last vertex to F′. Tracing from the far side gives
//! the front focal point F of transmissive elements. Done separately for the local x and y
//! axes, so cylindrical and astigmatic parts report two values.

use crate::build::{AMBIENT, SurfKind, World};
use crate::math::{CVec3, Vec3, c};
use crate::source::Ray;
use crate::trace::interface_split;
use serde::Serialize;

/// Focal lengths beyond this are reported as "no power".
const NO_POWER_MM: f64 = 1e6;

#[derive(Clone, Debug, Serialize)]
pub struct ElementParaxial {
    pub id: String,
    /// Wavelength used (that of the beam reaching the element, else of the first source).
    pub wavelength_nm: f64,
    /// Effective focal length per local axis [x, y] (mm; negative = diverging).
    pub efl_mm: [Option<f64>; 2],
    /// Back focal length (last vertex → F′, along the outgoing axis), per axis.
    pub bfl_mm: [Option<f64>; 2],
    /// Front focal length (first vertex → F, along the incoming axis), per axis.
    pub ffl_mm: [Option<f64>; 2],
    /// World positions of F′ and F (real or virtual), per axis.
    pub back_focus: [Option<[f64; 3]>; 2],
    pub front_focus: [Option<[f64; 3]>; 2],
}

struct Out {
    first: Vec3,
    last: Vec3,
    dir: Vec3,
}

/// Trace through the element only; with `branches` = None the dominant branch is taken and
/// the choices are returned, otherwise the given choices are replayed.
fn follow(world: &World, ei: usize, start: Vec3, dir: Vec3, wl: f64, perp: Vec3, branches: Option<&[bool]>) -> Option<(Out, Vec<bool>)> {
    let el = &world.elements[ei];
    let mut ray = Ray { pos: start, dir, wl, e: CVec3::real_times(perp, c(1.0, 0.0)), power: 1.0, launch_power: 1.0, opl: 0.0, medium: AMBIENT, depth: 0, order: 0, source: 0, record: false, kvec: None };
    let mut first = None;
    let mut last = start;
    let mut taken = vec![];
    for _ in 0..64 {
        let Some((t, si, pl)) = crate::wave::nearest_in(world, el, ray.pos, ray.dir) else { break };
        if si >= world.surfaces.len() {
            return None; // mount
        }
        let p = ray.pos + ray.dir * t;
        first.get_or_insert(p);
        last = p;
        let s = &world.surfaces[si];
        let SurfKind::Interface { .. } = s.kind else { return None };
        let n_w = s.frame.to_world_dir(s.shape.normal(pl));
        ray.pos = p;
        let (sp, _) = interface_split(world, &ray, si, n_w);
        let pr = sp.r.as_ref().map_or(0.0, |r| r.power);
        let pt = sp.t.as_ref().map_or(0.0, |r| r.power);
        let transmit = match branches {
            Some(b) => *b.get(taken.len())?,
            None => pt >= pr,
        };
        taken.push(transmit);
        let next = if transmit { sp.t? } else { sp.r? };
        ray = Ray { pos: p, power: 1.0, ..next };
    }
    if branches.is_some_and(|b| b.len() != taken.len()) {
        return None;
    }
    Some((Out { first: first?, last, dir: ray.dir }, taken))
}

/// (focal length, distance from the last vertex to the focus along the outgoing axis, focus)
fn focus(world: &World, ei: usize, origin: Vec3, axis: Vec3, perp: Vec3, wl: f64, reach: f64) -> Option<(f64, f64, Vec3, Vec3)> {
    let start = origin - axis * reach;
    let (chief, br) = follow(world, ei, start, axis, wl, perp, None)?;
    let h = (reach * 1e-5).max(1e-4);
    let (marg, _) = follow(world, ei, start + perp * h, axis, wl, perp, Some(&br))?;
    // crossing of the outgoing marginal ray with the outgoing chief ray, in the chief's frame:
    // transverse offset x and slope u of the marginal ray → s = −x/u (well conditioned)
    let (p0, d0, p1, d1) = (chief.last, chief.dir, marg.last, marg.dir);
    let off = (p1 - p0) - d0 * (p1 - p0).dot(d0);
    let slope_v = (d1 - d0 * d1.dot(d0)) / d1.dot(d0).max(1e-12);
    let (x, u) = if off.norm() > 1e-15 {
        let nh = off.normalize();
        (off.norm(), slope_v.dot(nh))
    } else {
        (0.0, slope_v.norm())
    };
    if u.abs() < 1e-15 {
        return None; // parallel: no power
    }
    // the marginal ray sits at x − s·… : crossing where x + u·s' = 0 along d0 from p1's foot
    let foot = (p1 - p0).dot(d0);
    let s = foot - x / u;
    let f_pt = p0 + d0 * s;
    let tan_a = slope_v.norm();
    let conv = u < 0.0;
    let f = h / tan_a.max(1e-300) * if conv { 1.0 } else { -1.0 };
    if !f.is_finite() || f.abs() > NO_POWER_MM {
        return None;
    }
    Some((f, s, f_pt, chief.first))
}

pub fn compute(world: &World, wavelength_of: &dyn Fn(&str) -> f64) -> Vec<ElementParaxial> {
    let mut out = vec![];
    for (ei, el) in world.elements.iter().enumerate() {
        if el.surfaces.is_empty() || world.sources.iter().any(|s| s.id == el.id) {
            continue;
        }
        let wl = wavelength_of(&el.id);
        let rot = el.frame.rot;
        let (ex, ey, ez) = (rot.col(0), rot.col(1), rot.col(2));
        let reach = el.radius * 2.0 + 10.0;
        let mut p = ElementParaxial { id: el.id.clone(), wavelength_nm: wl * 1e3, efl_mm: [None; 2], bfl_mm: [None; 2], ffl_mm: [None; 2], back_focus: [None; 2], front_focus: [None; 2] };
        let mut any = false;
        for (k, perp) in [ex, ey].into_iter().enumerate() {
            if let Some((f, s, pt, _)) = focus(world, ei, el.frame.origin, ez, perp, wl, reach) {
                p.efl_mm[k] = Some(f);
                p.bfl_mm[k] = Some(s);
                p.back_focus[k] = Some(pt.to_array());
                any = true;
                // front focus: trace from the far side (transmissive parts only)
                let back_side = el.frame.origin + ez * reach;
                if let Some((_, s2, pt2, _)) = focus(world, ei, back_side + ez * reach, -ez, perp, wl, reach) {
                    if follow(world, ei, el.frame.origin - ez * reach, ez, wl, perp, None).is_some_and(|(o, _)| o.dir.dot(ez) > 0.0) {
                        p.ffl_mm[k] = Some(s2);
                        p.front_focus[k] = Some(pt2.to_array());
                    }
                }
            }
        }
        if any {
            out.push(p);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(els: serde_json::Value) -> World {
        let s: crate::Scene = serde_json::from_value(serde_json::json!({ "ambient": "Vacuum", "elements": els })).unwrap();
        crate::build::build(&s).unwrap()
    }

    #[test]
    fn thick_lens_and_mirror_cardinal_points() {
        // plano-convex N-BK7, R = 51.5, curved side first, ct = 4: f = R/(n−1),
        // BFL = f − ct/n, FFL = f (front focal point measured from the curved vertex)
        let w = world(serde_json::json!([
            { "id": "G", "name": "G", "position": [0.0, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4, "center_thickness_mm": 4.0,
              "material": "N-BK7", "r1_mm": 51.5, "r2_mm": 1e30 },
            { "id": "M", "name": "M", "position": [300.0, 0.0, 0.0], "yaw": -45.0, "kind": "mirror", "diameter_mm": 25.4, "thickness_mm": 6.0,
              "substrate": "N-BK7", "radius_mm": -200.0, "coating": {"type": "ideal", "reflectance": 1.0} } ]));
        let r = compute(&w, &|_| 0.6328);
        let n = crate::material::find("N-BK7").unwrap().index(0.6328).re;
        let f = 51.5 / (n - 1.0);
        let g = r.iter().find(|p| p.id == "G").unwrap();
        assert!((g.efl_mm[0].unwrap() - f).abs() < 1e-5 * f, "EFL {:?} vs {f}", g.efl_mm);
        assert!((g.bfl_mm[0].unwrap() - (f - 4.0 / n)).abs() < 1e-5 * f, "BFL {:?}", g.bfl_mm);
        assert!((g.ffl_mm[0].unwrap() - f).abs() < 1e-5 * f, "FFL {:?}", g.ffl_mm);
        let bf = g.back_focus[0].unwrap();
        assert!((bf[0] - (2.0 + f - 4.0 / n)).abs() < 1e-3 && bf[1].abs() < 1e-6, "F′ at {bf:?}");
        // concave mirror R = 200 at 45°: f = R/2 · cos θ (tangential) / (R/2)/cos θ (sagittal);
        // here only check it is converging and on the reflected (+Y) side
        let m = r.iter().find(|p| p.id == "M").unwrap();
        let fm = m.back_focus[0].unwrap();
        assert!(m.efl_mm[0].unwrap() > 0.0 && fm[1] > 50.0, "mirror focus {fm:?}");
        assert!(m.front_focus[0].is_none(), "no front focus for a mirror");
    }

    #[test]
    fn diverging_and_cylindrical_lenses() {
        let w = world(serde_json::json!([
            { "id": "N", "name": "N", "position": [0.0, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4, "center_thickness_mm": 3.0,
              "material": "N-BK7", "r1_mm": -51.5, "r2_mm": 1e30 },
            { "id": "C", "name": "C", "position": [200.0, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4, "center_thickness_mm": 4.0,
              "material": "N-BK7", "r1_mm": 51.5, "r2_mm": 1e30, "cylindrical": true } ]));
        let r = compute(&w, &|_| 0.6328);
        let n = crate::material::find("N-BK7").unwrap().index(0.6328).re;
        let f = 51.5 / (n - 1.0);
        let neg = r.iter().find(|p| p.id == "N").unwrap();
        assert!((neg.efl_mm[0].unwrap() + f).abs() < 1e-5 * f, "diverging EFL {:?}", neg.efl_mm);
        assert!(neg.bfl_mm[0].unwrap() < 0.0 && neg.back_focus[0].unwrap()[0] < 0.0, "virtual focus upstream");
        let cyl = r.iter().find(|p| p.id == "C").unwrap();
        let powered: Vec<bool> = cyl.efl_mm.iter().map(|e| e.is_some()).collect();
        assert_eq!(powered.iter().filter(|b| **b).count(), 1, "one powered axis: {:?}", cyl.efl_mm);
        let fk = cyl.efl_mm.iter().flatten().next().unwrap();
        assert!((fk - f).abs() < 1e-5 * f);
    }
}
