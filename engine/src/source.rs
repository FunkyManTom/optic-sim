//! Ray generation.
//!
//! Laser beams are sampled from the Wigner distribution of a Gaussian-Schell-model beam,
//! which is a positive Gaussian in (x, θ) for any M² ≥ 1. In free space and in any
//! first-order (paraxial ABCD) system, Wigner functions are transported exactly along
//! geometric rays, so the ray density reproduces the true beam irradiance
//! w(z) = w₀√(1+(z/z_R)²), z_R = πw₀²/(M²λ) — including the diffraction-limited focus.
//! Aberrations are then captured by the exact (non-paraxial) ray trace.

use crate::build::{SourceDef, SourceGeom};
use crate::math::{C64, CVec3, Rng, Vec3, c};
use crate::scene::{Angular, Emitter};
use std::f64::consts::PI;

#[derive(Clone, Debug)]
pub struct Ray {
    pub pos: Vec3,
    pub dir: Vec3,
    /// Vacuum wavelength, µm.
    pub wl: f64,
    /// Unit complex polarisation vector (global frame), ⟂ dir.
    pub e: CVec3,
    /// Power carried (W).
    pub power: f64,
    pub launch_power: f64,
    /// Accumulated optical path length (mm).
    pub opl: f64,
    pub medium: usize,
    pub depth: u32,
    /// Number of times this ray took the weaker branch of a split (0 = primary beam, ≥1 = ghost / stray).
    pub order: u8,
    pub source: u16,
    pub record: bool,
    /// Wave vector (units of k₀) of an extraordinary ray in a uniaxial medium with double
    /// refraction; the ray (Poynting) direction `dir` then differs from k. None = isotropic / o-ray.
    pub kvec: Option<Vec3>,
}

/// Build the global polarisation vector for local Jones (jx, jy) on a ray with local direction d.
fn pol_vector(src: &SourceDef, d_local: Vec3, j: [C64; 2]) -> CVec3 {
    let ex = (Vec3::X - d_local * d_local.x).normalize();
    let ey = d_local.cross(ex);
    let exw = src.frame.to_world_dir(ex);
    let eyw = src.frame.to_world_dir(ey);
    CVec3::real_times(exw, j[0]).add(&CVec3::real_times(eyw, j[1])).normalized()
}

/// Direction about +z according to an angular distribution.
fn sample_dir(ang: &Angular, rng: &mut Rng) -> Vec3 {
    let phi = 2.0 * PI * rng.uniform();
    let (sp, cp) = phi.sin_cos();
    let from_cos = |ct: f64| {
        let st = (1.0 - ct * ct).max(0.0).sqrt();
        Vec3::new(st * cp, st * sp, ct)
    };
    match ang {
        Angular::Collimated => Vec3::Z,
        Angular::Lambertian { max_half_angle_deg } => {
            let smax = max_half_angle_deg.clamp(0.0, 90.0).to_radians().sin();
            let st = (rng.uniform() * smax * smax).sqrt();
            Vec3::new(st * cp, st * sp, (1.0 - st * st).sqrt())
        }
        Angular::UniformCone { half_angle_deg } => {
            let cmax = half_angle_deg.clamp(0.0, 180.0).to_radians().cos();
            from_cos(1.0 - rng.uniform() * (1.0 - cmax))
        }
        Angular::Gaussian { half_angle_deg } => {
            let s = half_angle_deg.to_radians().tan() / 2.0;
            Vec3::new(s * rng.normal(), s * rng.normal(), 1.0).normalize()
        }
        Angular::Isotropic => from_cos(1.0 - 2.0 * rng.uniform()),
    }
}

/// Emit the rays for launch index `i` (1 ray, or an orthogonal pair for unpolarised light).
/// `n_amb(λ)` is the ambient refractive index used to obtain the in-medium wavelength.
pub fn emit(src: &SourceDef, src_idx: u16, i: usize, n_rays: usize, n_amb: f64, rng: &mut Rng, record: bool, out: &mut Vec<Ray>) {
    let wl = src.sampler.sample_um(rng);
    let (pos_l, dir_l) = match &src.geom {
        SourceGeom::Laser { waist, waist_z, m2 } => {
            let lam_mm = wl * 1e-3 / n_amb;
            let mut p = [0.0; 2];
            let mut u = [0.0; 2];
            for a in 0..2 {
                let theta = m2[a] * lam_mm / (PI * waist[a]); // far-field 1/e² half-angle
                let x = 0.5 * waist[a] * rng.normal();
                let s = 0.5 * theta * rng.normal();
                u[a] = s;
                p[a] = x - waist_z[a] * s;
            }
            (Vec3::new(p[0], p[1], 0.0), Vec3::new(u[0], u[1], 1.0).normalize())
        }
        SourceGeom::Extended { emitter, angular } => match emitter {
            Emitter::Sphere { radius_mm } => {
                let n = sample_dir(&Angular::Isotropic, rng);
                let d = sample_dir(angular, rng);
                // rotate d from +z to n
                let t1 = n.any_perp();
                let t2 = n.cross(t1);
                (n * *radius_mm, (t1 * d.x + t2 * d.y + n * d.z).normalize())
            }
            em => {
                let p = match em {
                    Emitter::Point => Vec3::ZERO,
                    Emitter::Disk { radius_mm } => {
                        let r = radius_mm * rng.uniform().sqrt();
                        let a = 2.0 * PI * rng.uniform();
                        Vec3::new(r * a.cos(), r * a.sin(), 0.0)
                    }
                    Emitter::Rect { width_mm, height_mm } => Vec3::new((rng.uniform() - 0.5) * width_mm, (rng.uniform() - 0.5) * height_mm, 0.0),
                    Emitter::Gaussian { w_mm } => Vec3::new(0.5 * w_mm * rng.normal(), 0.5 * w_mm * rng.normal(), 0.0),
                    Emitter::Sphere { .. } => unreachable!(),
                };
                (p, sample_dir(angular, rng))
            }
        },
    };
    let pos = src.frame.to_world_point(pos_l);
    let dir = src.frame.to_world_dir(dir_l);
    let p_each = src.power / n_rays as f64;
    let mk = |e: CVec3, power: f64| Ray {
        pos,
        dir,
        wl,
        e,
        power,
        launch_power: power,
        opl: 0.0,
        medium: 0,
        depth: 0,
        order: 0,
        source: src_idx,
        record,
        kvec: None,
    };
    let _ = i;
    match src.jones {
        Some(j) => out.push(mk(pol_vector(src, dir_l, j), p_each)),
        None => {
            // Unpolarised = incoherent sum of two orthogonal linear states, each with half the power.
            let a = 2.0 * PI * rng.uniform();
            let (s, co) = a.sin_cos();
            out.push(mk(pol_vector(src, dir_l, [c(co, 0.0), c(s, 0.0)]), p_each * 0.5));
            out.push(mk(pol_vector(src, dir_l, [c(-s, 0.0), c(co, 0.0)]), p_each * 0.5));
        }
    }
}
