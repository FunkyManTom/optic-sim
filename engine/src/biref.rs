//! Double refraction in uniaxial media (walk-off): ordinary / extraordinary ray splitting.
//!
//! Wave vectors are in units of k₀. The extraordinary wave satisfies the index-ellipsoid
//! relation (k·ĉ)²/n_o² + (|k|² − (k·ĉ)²)/n_e² = 1; its energy (ray) direction is the normal
//! to that index surface, s ∝ ∇_k F = k/n_e² + (1/n_o² − 1/n_e²)(k·ĉ)ĉ, and its phase
//! advances by k·s per unit length along the ray. At interfaces the tangential wave vector is
//! conserved. Fresnel amplitudes are taken from the isotropic formulas evaluated with the
//! mode's own phase index (an approximation; the anisotropic coefficients differ by a few % at
//! most for common crystals), and e↔o mode conversion on internal reflection is neglected.

use crate::build::{SurfKind, World};
use crate::math::{CVec3, Vec3};
use crate::source::Ray;
use crate::trace::interface_split;

fn coeffs(world: &World, medium: usize, wl: f64) -> Option<(f64, f64)> {
    let m = &world.media[medium].mat;
    let no = m.index(wl).re;
    let ne = m.index_e(wl)?.re;
    Some((1.0 / (no * no) - 1.0 / (ne * ne), 1.0 / (ne * ne)))
}

/// Extraordinary wave vector with tangential part `kt` (⟂ m) travelling into direction `m`.
pub fn e_wavevector(a: f64, b: f64, c: Vec3, kt: Vec3, m: Vec3) -> Option<Vec3> {
    let tc = kt.dot(c);
    let mc = m.dot(c);
    let qa = a * mc * mc + b;
    let qb = 2.0 * a * tc * mc;
    let qc = a * tc * tc + b * kt.norm2() - 1.0;
    let disc = qb * qb - 4.0 * qa * qc;
    if disc < 0.0 {
        return None;
    }
    let q = (-qb + disc.sqrt()) / (2.0 * qa);
    if q <= 0.0 {
        return None;
    }
    Some(kt + m * q)
}

/// Energy (ray) direction of an extraordinary wave vector.
pub fn e_ray_dir(a: f64, b: f64, c: Vec3, k: Vec3) -> Vec3 {
    (k * b + c * (a * k.dot(c))).normalize()
}

/// Interface interaction that supports uniaxial media with double refraction. Returns the
/// child rays (with `pos` unset), the absorbed power and whether the incoming medium was
/// inconsistent.
pub fn interface_children(world: &World, ray: &Ray, si: usize, n_w: Vec3) -> (Vec<Ray>, f64, bool) {
    let SurfKind::Interface { .. } = &world.surfaces[si].kind else { unreachable!() };
    let mut kids = vec![];
    if let Some(k) = ray.kvec {
        // extraordinary ray leaving / reflecting inside a birefringent medium
        let mut fake = ray.clone();
        fake.dir = k.normalize();
        fake.kvec = None;
        // D (⟂ k) carries the transverse field for the interface: drop the walk-off component
        let ev = fake.e.add(&CVec3::real_times(fake.dir, -fake.e.proj(fake.dir)));
        fake.e = ev.normalized();
        let (sp, mm) = interface_split(world, &fake, si, n_w);
        let from_neg = k.dot(n_w) > 0.0;
        let fwd = if from_neg { n_w } else { -n_w };
        let kt = k - n_w * k.dot(n_w);
        let mut tir_power = 0.0;
        if let Some(mut t) = sp.t {
            let n2 = world.media[t.medium].mat.index(ray.wl).re;
            if kt.norm2() < n2 * n2 {
                t.dir = (kt + fwd * (n2 * n2 - kt.norm2()).sqrt()).normalize();
                let ev = t.e.add(&CVec3::real_times(t.dir, -t.e.proj(t.dir)));
                t.e = ev.normalized();
                t.kvec = None;
                kids.push(t);
            } else {
                tir_power = t.power;
            }
        }
        if let Some(mut r) = sp.r {
            if let (Some(ax), Some((a, b))) = (world.media[r.medium].optic_axis, coeffs(world, r.medium, ray.wl)) {
                if let Some(kr) = e_wavevector(a, b, ax, kt, -fwd) {
                    r.kvec = Some(kr);
                    r.dir = e_ray_dir(a, b, ax, kr);
                }
            }
            r.power += tir_power;
            kids.push(r);
        }
        return (kids, sp.absorbed, mm);
    }
    let (sp, mm) = interface_split(world, ray, si, n_w);
    if let Some(r) = sp.r {
        kids.push(r);
    }
    if let Some(t) = sp.t {
        let med = &world.media[t.medium];
        match (med.double_refraction, med.optic_axis, coeffs(world, t.medium, ray.wl)) {
            (true, Some(ax), Some((a, b))) => {
                let o_dir = t.dir.cross(ax);
                if o_dir.norm() < 1e-9 {
                    kids.push(t); // along the optic axis: no splitting
                } else {
                    let o_dir = o_dir.normalize();
                    let po = t.e.proj(o_dir).norm_sqr();
                    let mut o = t.clone();
                    o.e = CVec3::from_real(o_dir);
                    o.power = t.power * po;
                    // e-wave from tangential phase matching with the incoming wave
                    let n1 = world.media[ray.medium].mat.index(ray.wl).re;
                    let from_neg = ray.dir.dot(n_w) > 0.0;
                    let fwd = if from_neg { n_w } else { -n_w };
                    let kt = (ray.dir - n_w * ray.dir.dot(n_w)) * n1;
                    if o.power > 0.0 {
                        kids.push(o);
                    }
                    if let Some(ke) = e_wavevector(a, b, ax, kt, fwd) {
                        let s = e_ray_dir(a, b, ax, ke);
                        let mut e = t.clone();
                        // E of the e-wave: ⟂ s, in the plane of k and ĉ
                        let ed = ax - s * ax.dot(s);
                        e.e = CVec3::from_real(if ed.norm() > 1e-9 { ed.normalize() } else { s.any_perp() });
                        e.power = t.power * (1.0 - po).max(0.0);
                        e.dir = s;
                        e.kvec = Some(ke);
                        if e.power > 0.0 {
                            kids.push(e);
                        }
                    }
                }
            }
            _ => kids.push(t),
        }
    }
    (kids, sp.absorbed, mm)
}
