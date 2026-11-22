//! Small, dependency-free vector math used throughout the engine.
//!
//! Conventions: lengths in millimetres, wavelengths in micrometres (µm) inside
//! the physics code (the scene/UI layer uses nanometres and converts).

use num_complex::Complex64;
use serde::{Deserialize, Serialize};
use std::ops::{Add, AddAssign, Div, Mul, Neg, Sub};

pub type C64 = Complex64;

pub const C0: C64 = C64 { re: 0.0, im: 0.0 };
pub const C1: C64 = C64 { re: 1.0, im: 0.0 };

#[inline]
pub fn c(re: f64, im: f64) -> C64 {
    C64 { re, im }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Vec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl Vec3 {
    pub const ZERO: Vec3 = Vec3 { x: 0.0, y: 0.0, z: 0.0 };
    pub const X: Vec3 = Vec3 { x: 1.0, y: 0.0, z: 0.0 };
    pub const Y: Vec3 = Vec3 { x: 0.0, y: 1.0, z: 0.0 };
    pub const Z: Vec3 = Vec3 { x: 0.0, y: 0.0, z: 1.0 };

    #[inline]
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Vec3 { x, y, z }
    }
    #[inline]
    pub fn dot(self, o: Vec3) -> f64 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    #[inline]
    pub fn cross(self, o: Vec3) -> Vec3 {
        Vec3::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
    #[inline]
    pub fn norm2(self) -> f64 {
        self.dot(self)
    }
    #[inline]
    pub fn norm(self) -> f64 {
        self.norm2().sqrt()
    }
    #[inline]
    pub fn normalize(self) -> Vec3 {
        let n = self.norm();
        if n > 0.0 { self * (1.0 / n) } else { self }
    }
    /// Any unit vector perpendicular to `self` (which must be non-zero).
    pub fn any_perp(self) -> Vec3 {
        let a = if self.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        self.cross(a).normalize()
    }
    pub fn to_array(self) -> [f64; 3] {
        [self.x, self.y, self.z]
    }
    pub fn from_array(a: [f64; 3]) -> Vec3 {
        Vec3::new(a[0], a[1], a[2])
    }
}

impl Add for Vec3 {
    type Output = Vec3;
    #[inline]
    fn add(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl AddAssign for Vec3 {
    #[inline]
    fn add_assign(&mut self, o: Vec3) {
        self.x += o.x;
        self.y += o.y;
        self.z += o.z;
    }
}
impl Sub for Vec3 {
    type Output = Vec3;
    #[inline]
    fn sub(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f64> for Vec3 {
    type Output = Vec3;
    #[inline]
    fn mul(self, s: f64) -> Vec3 {
        Vec3::new(self.x * s, self.y * s, self.z * s)
    }
}
impl Div<f64> for Vec3 {
    type Output = Vec3;
    #[inline]
    fn div(self, s: f64) -> Vec3 {
        Vec3::new(self.x / s, self.y / s, self.z / s)
    }
}
impl Neg for Vec3 {
    type Output = Vec3;
    #[inline]
    fn neg(self) -> Vec3 {
        Vec3::new(-self.x, -self.y, -self.z)
    }
}

/// Complex 3-vector: the (unit-normalised) electric-field polarisation state of a ray
/// in global coordinates, following the 3D polarisation ray-tracing formalism
/// (Chipman, "Polarized Light and Optical Systems", ch. 9).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CVec3 {
    pub x: C64,
    pub y: C64,
    pub z: C64,
}

impl CVec3 {
    pub fn from_real(v: Vec3) -> Self {
        CVec3 { x: c(v.x, 0.0), y: c(v.y, 0.0), z: c(v.z, 0.0) }
    }
    /// Projection onto a real unit vector: <e, v> (no conjugation of the real basis).
    #[inline]
    pub fn proj(&self, v: Vec3) -> C64 {
        self.x * v.x + self.y * v.y + self.z * v.z
    }
    #[inline]
    pub fn norm2(&self) -> f64 {
        self.x.norm_sqr() + self.y.norm_sqr() + self.z.norm_sqr()
    }
    #[inline]
    pub fn scale(&self, s: C64) -> CVec3 {
        CVec3 { x: self.x * s, y: self.y * s, z: self.z * s }
    }
    #[inline]
    pub fn add(&self, o: &CVec3) -> CVec3 {
        CVec3 { x: self.x + o.x, y: self.y + o.y, z: self.z + o.z }
    }
    #[inline]
    pub fn real_times(v: Vec3, a: C64) -> CVec3 {
        CVec3 { x: a * v.x, y: a * v.y, z: a * v.z }
    }
    pub fn normalized(&self) -> CVec3 {
        let n = self.norm2().sqrt();
        if n > 0.0 { self.scale(c(1.0 / n, 0.0)) } else { *self }
    }
}

/// Row-major 3x3 rotation matrix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat3(pub [[f64; 3]; 3]);

impl Mat3 {
    pub const I: Mat3 = Mat3([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]);
    pub fn from_cols(a: Vec3, b: Vec3, c: Vec3) -> Mat3 {
        Mat3([[a.x, b.x, c.x], [a.y, b.y, c.y], [a.z, b.z, c.z]])
    }
    pub fn col(&self, i: usize) -> Vec3 {
        Vec3::new(self.0[0][i], self.0[1][i], self.0[2][i])
    }
    #[inline]
    pub fn mul_vec(&self, v: Vec3) -> Vec3 {
        let m = &self.0;
        Vec3::new(
            m[0][0] * v.x + m[0][1] * v.y + m[0][2] * v.z,
            m[1][0] * v.x + m[1][1] * v.y + m[1][2] * v.z,
            m[2][0] * v.x + m[2][1] * v.y + m[2][2] * v.z,
        )
    }
    #[inline]
    pub fn transpose_mul_vec(&self, v: Vec3) -> Vec3 {
        let m = &self.0;
        Vec3::new(
            m[0][0] * v.x + m[1][0] * v.y + m[2][0] * v.z,
            m[0][1] * v.x + m[1][1] * v.y + m[2][1] * v.z,
            m[0][2] * v.x + m[1][2] * v.y + m[2][2] * v.z,
        )
    }
    pub fn mul(&self, o: &Mat3) -> Mat3 {
        let mut r = [[0.0; 3]; 3];
        for (i, row) in r.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v = (0..3).map(|k| self.0[i][k] * o.0[k][j]).sum();
            }
        }
        Mat3(r)
    }
    pub fn rot_x(a: f64) -> Mat3 {
        let (s, c) = a.sin_cos();
        Mat3([[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]])
    }
    pub fn rot_y(a: f64) -> Mat3 {
        let (s, c) = a.sin_cos();
        Mat3([[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]])
    }
    pub fn rot_z(a: f64) -> Mat3 {
        let (s, c) = a.sin_cos();
        Mat3([[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]])
    }
}

/// Rigid placement of an element on the optical table.
///
/// World frame: X/Y span the table surface, Z points up.
/// Element-local frame: local +z is the element's optical axis (light nominally
/// travels along +z), local y is "up" when pitch/roll are zero.
/// With yaw = 0 the optical axis points along world +X.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub origin: Vec3,
    /// Columns are the local x, y, z axes expressed in world coordinates.
    pub rot: Mat3,
}

impl Frame {
    pub fn from_pose(position: [f64; 3], yaw_deg: f64, pitch_deg: f64, roll_deg: f64) -> Frame {
        // Base mapping: local x -> world Y, local y -> world Z, local z -> world X.
        let base = Mat3::from_cols(Vec3::Y, Vec3::Z, Vec3::X);
        let r = Mat3::rot_z(yaw_deg.to_radians())
            .mul(&base)
            .mul(&Mat3::rot_x(-pitch_deg.to_radians()))
            .mul(&Mat3::rot_z(roll_deg.to_radians()));
        Frame { origin: Vec3::from_array(position), rot: r }
    }
    #[inline]
    pub fn to_local_point(&self, p: Vec3) -> Vec3 {
        self.rot.transpose_mul_vec(p - self.origin)
    }
    #[inline]
    pub fn to_local_dir(&self, d: Vec3) -> Vec3 {
        self.rot.transpose_mul_vec(d)
    }
    #[inline]
    pub fn to_world_point(&self, p: Vec3) -> Vec3 {
        self.rot.mul_vec(p) + self.origin
    }
    #[inline]
    pub fn to_world_dir(&self, d: Vec3) -> Vec3 {
        self.rot.mul_vec(d)
    }
}

/// xoshiro256++ PRNG (public-domain algorithm by Blackman & Vigna), seeded via splitmix64.
/// Deterministic per (seed, stream) so simulations are exactly reproducible.
#[derive(Clone)]
pub struct Rng {
    s: [u64; 4],
    spare_normal: Option<f64>,
}

impl Rng {
    pub fn new(seed: u64, stream: u64) -> Rng {
        let mut sm = seed ^ stream.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut next = || {
            sm = sm.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = sm;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        Rng { s: [next(), next(), next(), next()], spare_normal: None }
    }
    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        let s = &mut self.s;
        let result = (s[0].wrapping_add(s[3])).rotate_left(23).wrapping_add(s[0]);
        let t = s[1] << 17;
        s[2] ^= s[0];
        s[3] ^= s[1];
        s[1] ^= s[2];
        s[0] ^= s[3];
        s[2] ^= t;
        s[3] = s[3].rotate_left(45);
        result
    }
    /// Uniform in [0, 1).
    #[inline]
    pub fn uniform(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 * (1.0 / (1u64 << 53) as f64)
    }
    /// Standard normal deviate (Marsaglia polar method).
    pub fn normal(&mut self) -> f64 {
        if let Some(v) = self.spare_normal.take() {
            return v;
        }
        loop {
            let u = 2.0 * self.uniform() - 1.0;
            let v = 2.0 * self.uniform() - 1.0;
            let s = u * u + v * v;
            if s > 0.0 && s < 1.0 {
                let m = (-2.0 * s.ln() / s).sqrt();
                self.spare_normal = Some(v * m);
                return u * m;
            }
        }
    }
}

/// Inverse-CDF sampler over a tabulated, piecewise-linear density.
#[derive(Clone, Debug)]
pub struct Cdf1D {
    pub x: Vec<f64>,
    pub cdf: Vec<f64>,
    pub pdf: Vec<f64>,
}

impl Cdf1D {
    pub fn new(x: Vec<f64>, pdf: Vec<f64>) -> Cdf1D {
        assert!(x.len() == pdf.len() && x.len() >= 2);
        let mut cdf = vec![0.0; x.len()];
        for i in 1..x.len() {
            cdf[i] = cdf[i - 1] + 0.5 * (pdf[i] + pdf[i - 1]).max(0.0) * (x[i] - x[i - 1]);
        }
        let total = *cdf.last().unwrap();
        if total > 0.0 {
            for v in cdf.iter_mut() {
                *v /= total;
            }
        }
        Cdf1D { x, cdf, pdf }
    }
    /// Sample exactly from the piecewise-linear density (solves the quadratic per bin).
    pub fn sample(&self, u: f64) -> f64 {
        let i = match self.cdf.binary_search_by(|v| v.partial_cmp(&u).unwrap()) {
            Ok(i) => return self.x[i],
            Err(i) => i.clamp(1, self.x.len() - 1),
        };
        let (x0, x1) = (self.x[i - 1], self.x[i]);
        let (c0, c1) = (self.cdf[i - 1], self.cdf[i]);
        if c1 <= c0 {
            return x0;
        }
        let (p0, p1) = (self.pdf[i - 1].max(0.0), self.pdf[i].max(0.0));
        let frac = (u - c0) / (c1 - c0);
        // density over bin p(t) = p0 + (p1-p0) t, t in [0,1]; solve ∫ = frac * ∫total
        let a = 0.5 * (p1 - p0);
        let b = p0;
        let target = frac * (0.5 * (p0 + p1));
        let t = if a.abs() < 1e-14 * (b.abs() + 1e-300) {
            if b > 0.0 { target / b } else { frac }
        } else {
            let disc = (b * b + 4.0 * a * target).max(0.0);
            (-b + disc.sqrt()) / (2.0 * a)
        };
        x0 + t.clamp(0.0, 1.0) * (x1 - x0)
    }
}

/// Linear interpolation in a sorted table (clamped at the ends).
pub fn interp(xs: &[f64], ys: &[f64], x: f64) -> f64 {
    if x <= xs[0] {
        return ys[0];
    }
    if x >= xs[xs.len() - 1] {
        return ys[ys.len() - 1];
    }
    let i = xs.partition_point(|&v| v < x).max(1);
    let t = (x - xs[i - 1]) / (xs[i] - xs[i - 1]);
    ys[i - 1] + t * (ys[i] - ys[i - 1])
}
