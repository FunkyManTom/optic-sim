//! Surface shapes, analytic/Newton ray intersection, normals and clipping bounds.
//! All computations here are in the surface's local frame (vertex at origin, axis +z).

use crate::math::Vec3;
use serde::{Deserialize, Serialize};

pub const T_MIN: f64 = 1e-7; // mm; minimum travel distance to accept a new intersection

/// Surface sag shapes. The vertex sits at the local origin with the normal +z there.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Shape {
    Plane,
    /// Conic + even asphere: z = c r²/(1+√(1−(1+k)c²r²)) + Σ aᵢ r^(2i+4)
    ///   + Σ βⱼ r^(j+1)                      (odd/general polynomial, e.g. axicons)
    ///   + Forbes Q-bfs departure (see `Qbfs`).
    /// `cylindrical`: curvature only along local y (r² → y²).
    Conic {
        curvature: f64,
        conic: f64,
        #[serde(default)]
        asph: Vec<f64>,
        #[serde(default)]
        cylindrical: bool,
        #[serde(default)]
        odd: Vec<f64>,
        #[serde(default)]
        qbfs: Option<Qbfs>,
    },
    /// Circular cylinder about the local z axis (used for lens/mirror edges).
    Cylinder { radius: f64, cx: f64, cy: f64 },
}

/// Forbes slope-orthogonal ("Q-bfs") asphere departure on a conic base
/// (G. W. Forbes, Opt. Express 15, 5218 (2007); conic generalisation Opt. Express 19, 9923
/// (2011)), as used by Zemax's Q-type asphere (type 0):
///   Δz = u²(1−u²) · φ(ρ) · Σ aₘ Qₘᵇᶠˢ(u²),   u = ρ/ρ_norm,
///   φ = √((1 − k c²ρ²)/(1 − (1+k) c²ρ²)).
/// Qₘ are evaluated with Forbes' recurrence/Clenshaw scheme (as in prysm/optiland).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Qbfs {
    pub norm_radius: f64,
    pub coeffs: Vec<f64>,
}

impl Qbfs {
    /// S(x) = Σ aₘ Qₘ(x), x = u².
    pub fn sum(&self, x: f64) -> f64 {
        let cs = &self.coeffs;
        let m = match cs.iter().rposition(|v| *v != 0.0) {
            Some(m) => m,
            None => return 0.0,
        };
        // recurrence coefficients f(n), g(n), h(n)
        let mut f: Vec<f64> = vec![0.0; m + 1];
        let mut g: Vec<f64> = vec![0.0; m + 1];
        let mut h: Vec<f64> = vec![0.0; m + 1];
        f[0] = 2.0;
        g[0] = -0.5;
        if m >= 1 {
            f[1] = 19f64.sqrt() / 2.0;
        }
        for n in 0..=m {
            if n >= 2 {
                f[n] = ((n * (n + 1) + 3) as f64 - g[n - 1].powi(2) - h[n - 2].powi(2)).sqrt();
            }
            // h(n) uses f(n); g(n) for n ≥ 1 uses f(n) and g/h(n−1)
            let nn = (n + 2) as f64;
            h[n] = -nn * (nn - 1.0) / (2.0 * f[n]);
            if n >= 1 {
                g[n] = -(1.0 + g[n - 1] * h[n - 1]) / f[n];
            }
        }
        // change of basis to the orthonormal Pn
        let mut b = vec![0.0; m + 1];
        b[m] = cs[m] / f[m];
        if m >= 1 {
            b[m - 1] = (cs[m - 1] - g[m - 1] * b[m]) / f[m - 1];
        }
        for i in (0..m.saturating_sub(1)).rev() {
            b[i] = (cs[i] - g[i] * b[i + 1] - h[i] * b[i + 2]) / f[i];
        }
        // Clenshaw
        let p = 2.0 - 4.0 * x;
        let mut al = vec![0.0; m + 2];
        al[m] = b[m];
        if m >= 1 {
            al[m - 1] = b[m - 1] + p * al[m];
        }
        for i in (0..m.saturating_sub(1)).rev() {
            al[i] = b[i] + p * al[i + 1] - al[i + 2];
        }
        if m > 0 { 2.0 * (al[0] + al[1]) } else { 2.0 * al[0] }
    }
}

impl Shape {
    pub fn conic(radius_mm: f64, k: f64, asph: Vec<f64>, cylindrical: bool) -> Shape {
        Shape::general(radius_mm, k, asph, vec![], None, cylindrical)
    }

    pub fn general(radius_mm: f64, k: f64, asph: Vec<f64>, odd: Vec<f64>, qbfs: Option<Qbfs>, cylindrical: bool) -> Shape {
        let flat = !radius_mm.is_finite() || radius_mm.abs() > 1e12 || radius_mm == 0.0;
        let no_extra = asph.iter().all(|a| *a == 0.0) && odd.iter().all(|a| *a == 0.0) && qbfs.as_ref().is_none_or(|q| q.coeffs.iter().all(|a| *a == 0.0));
        if flat && no_extra {
            return Shape::Plane;
        }
        let c = if flat { 0.0 } else { 1.0 / radius_mm };
        Shape::Conic { curvature: c, conic: if flat { 0.0 } else { k }, asph, cylindrical, odd, qbfs }
    }

    /// A non-zero r¹ term (cone / axicon) makes the surface non-differentiable at its vertex,
    /// so paraxial (first-order) optics is undefined there.
    pub fn is_conical(&self) -> bool {
        matches!(self, Shape::Conic { odd, .. } if odd.first().is_some_and(|b| *b != 0.0))
    }

    fn has_departure(&self) -> bool {
        matches!(self, Shape::Conic { asph, odd, qbfs, .. } if !asph.is_empty() || !odd.is_empty() || qbfs.is_some())
    }

    /// Radial sag z(r²) and dz/d(r²) for the Conic shape (NaN outside the conic domain).
    fn radial(&self, r2: f64) -> (f64, f64) {
        let Shape::Conic { curvature: c, conic: k, asph, odd, qbfs, .. } = self else { return (0.0, 0.0) };
        let (c, k) = (*c, *k);
        let arg = 1.0 - (1.0 + k) * c * c * r2;
        if arg < 0.0 {
            return (f64::NAN, f64::NAN);
        }
        let sq = arg.sqrt();
        let mut z = c * r2 / (1.0 + sq);
        let mut dz = c / (2.0 * sq.max(1e-300));
        let mut rp = r2 * r2;
        for (i, a) in asph.iter().enumerate() {
            z += a * rp;
            dz += a * (i as f64 + 2.0) * rp / r2.max(1e-300);
            rp *= r2;
        }
        if !odd.is_empty() {
            let r = r2.sqrt().max(1e-12);
            let mut rp = r;
            for (j, b) in odd.iter().enumerate() {
                let p = (j + 1) as f64;
                z += b * rp;
                // d(r^p)/d(r²) = p r^(p−2) / 2
                dz += b * p * rp / (2.0 * r * r);
                rp *= r;
            }
        }
        if let Some(q) = qbfs {
            let rn2 = q.norm_radius * q.norm_radius;
            let x = r2 / rn2;
            let num = (1.0 - k * c * c * r2).max(1e-300);
            let den = arg.max(1e-300);
            let phi = (num / den).sqrt();
            let dphi = 0.5 * phi * (-k * c * c / num + (1.0 + k) * c * c / den);
            let s = q.sum(x);
            let hh = 1e-6;
            let ds = (q.sum(x + hh) - q.sum(x - hh)) / (2.0 * hh);
            let pp = x * (1.0 - x);
            z += pp * phi * s;
            dz += ((1.0 - 2.0 * x) * phi * s + pp * phi * ds) / rn2 + pp * s * dphi;
        }
        (z, dz)
    }

    /// Sag z(x, y) for sag-type shapes (0 for plane; NaN beyond the conic's domain).
    pub fn sag(&self, x: f64, y: f64) -> f64 {
        match self {
            Shape::Plane | Shape::Cylinder { .. } => 0.0,
            Shape::Conic { cylindrical, .. } => {
                let r2 = if *cylindrical { y * y } else { x * x + y * y };
                self.radial(r2).0
            }
        }
    }

    /// (∂z/∂x, ∂z/∂y) of the sag.
    fn sag_grad(&self, x: f64, y: f64) -> (f64, f64) {
        match self {
            Shape::Conic { cylindrical, .. } => {
                let r2 = if *cylindrical { y * y } else { x * x + y * y };
                let ds = self.radial(r2).1;
                let ds = if ds.is_finite() { ds } else { 0.0 };
                let gx = if *cylindrical { 0.0 } else { 2.0 * x * ds };
                (gx, 2.0 * y * ds)
            }
            _ => (0.0, 0.0),
        }
    }

    /// Unit normal at a point on the surface. For sag shapes it points toward +z;
    /// for the cylinder it points radially outward.
    pub fn normal(&self, p: Vec3) -> Vec3 {
        match self {
            Shape::Plane => Vec3::Z,
            Shape::Cylinder { cx, cy, .. } => Vec3::new(p.x - cx, p.y - cy, 0.0).normalize(),
            Shape::Conic { .. } => {
                let (gx, gy) = self.sag_grad(p.x, p.y);
                Vec3::new(-gx, -gy, 1.0).normalize()
            }
        }
    }

    /// Candidate intersection distances (ascending, > T_MIN) of the ray o + t d with the shape.
    pub fn intersect(&self, o: Vec3, d: Vec3, out: &mut [f64; 2]) -> usize {
        let mut n = 0;
        let mut push = |t: f64, out: &mut [f64; 2]| {
            if t > T_MIN && t.is_finite() && n < 2 {
                out[n] = t;
                n += 1;
            }
        };
        match self {
            Shape::Plane => {
                if d.z.abs() > 1e-15 {
                    push(-o.z / d.z, out);
                }
            }
            Shape::Cylinder { radius, cx, cy } => {
                let (ox, oy) = (o.x - cx, o.y - cy);
                let a = d.x * d.x + d.y * d.y;
                if a < 1e-18 {
                    return 0;
                }
                let b = ox * d.x + oy * d.y;
                let cc = ox * ox + oy * oy - radius * radius;
                let disc = b * b - a * cc;
                if disc < 0.0 {
                    return 0;
                }
                let s = disc.sqrt();
                push((-b - s) / a, out);
                push((-b + s) / a, out);
            }
            Shape::Conic { curvature: c, conic: k, cylindrical, .. } => {
                let c = *c;
                let w = (1.0 + k) * c;
                let (dx, ox) = if *cylindrical { (0.0, 0.0) } else { (d.x, o.x) };
                // Quadric c(x²+y²) − 2z + (1+k)c z² = 0
                let a = c * (dx * dx + d.y * d.y) + w * d.z * d.z;
                let b = 2.0 * (c * (ox * dx + o.y * d.y) - d.z + w * o.z * d.z);
                let cc = c * (ox * ox + o.y * o.y) - 2.0 * o.z + w * o.z * o.z;
                let mut roots = [f64::NAN; 2];
                if a.abs() < 1e-14 * (b.abs() + 1e-300) {
                    if b.abs() > 0.0 {
                        roots[0] = -cc / b;
                    }
                } else {
                    let disc = b * b - 4.0 * a * cc;
                    if disc >= 0.0 {
                        let q = -0.5 * (b + b.signum() * disc.sqrt());
                        let (r1, r2) = (q / a, if q != 0.0 { cc / q } else { f64::NAN });
                        roots = if r1 < r2 { [r1, r2] } else { [r2, r1] };
                    }
                }
                for mut t in roots {
                    if !t.is_finite() {
                        continue;
                    }
                    let z = o.z + t * d.z;
                    // Only the sheet containing the vertex.
                    if w * z >= 1.0 && c != 0.0 {
                        continue;
                    }
                    if self.has_departure() {
                        match self.newton(o, d, t) {
                            Some(tn) => t = tn,
                            None => continue,
                        }
                    }
                    push(t, out);
                }
                if n == 2 && out[1] < out[0] {
                    out.swap(0, 1);
                }
            }
        }
        n
    }

    fn newton(&self, o: Vec3, d: Vec3, t0: f64) -> Option<f64> {
        let mut t = t0;
        for _ in 0..30 {
            let p = o + d * t;
            let s = self.sag(p.x, p.y);
            if !s.is_finite() {
                return None;
            }
            let f = p.z - s;
            let (gx, gy) = self.sag_grad(p.x, p.y);
            let fp = d.z - gx * d.x - gy * d.y;
            if fp.abs() < 1e-15 {
                return None;
            }
            let dt = f / fp;
            t -= dt;
            if dt.abs() < 1e-12 {
                return Some(t);
            }
        }
        None
    }
}

/// Clipping region in the surface's local frame.
#[derive(Clone, Debug)]
pub enum Bound {
    None,
    Circle { r: f64, cx: f64, cy: f64 },
    Rect { hx: f64, hy: f64, cx: f64, cy: f64 },
    /// Inside `outer` but not inside `hole` (apertures, irises, slits).
    Ring { outer: Box<Bound>, hole: Box<Bound> },
    /// Inside a convex set of half-spaces (point, outward normal) — prism faces.
    Hull(Vec<(Vec3, Vec3)>),
    /// Between two sag surfaces along z (lens / mirror edge cylinders).
    Between { front: Shape, z_front: f64, back: Shape, z_back: f64 },
}

impl Bound {
    pub fn contains(&self, p: Vec3) -> bool {
        match self {
            Bound::None => true,
            Bound::Circle { r, cx, cy } => (p.x - cx).powi(2) + (p.y - cy).powi(2) <= r * r,
            Bound::Rect { hx, hy, cx, cy } => (p.x - cx).abs() <= *hx && (p.y - cy).abs() <= *hy,
            Bound::Ring { outer, hole } => outer.contains(p) && !hole.contains(p),
            Bound::Hull(planes) => planes.iter().all(|(q, n)| (p - *q).dot(*n) <= 1e-9),
            Bound::Between { front, z_front, back, z_back } => {
                let zf = z_front + front.sag(p.x, p.y);
                let zb = z_back + back.sag(p.x, p.y);
                let (lo, hi) = if zf <= zb { (zf, zb) } else { (zb, zf) };
                p.z >= lo - 1e-9 && p.z <= hi + 1e-9
            }
        }
    }
    /// Rough radius of the bounded region (for bounding spheres).
    pub fn extent(&self) -> f64 {
        match self {
            Bound::None => 1e6,
            Bound::Circle { r, cx, cy } => r + cx.hypot(*cy),
            Bound::Rect { hx, hy, cx, cy } => hx.hypot(*hy) + cx.hypot(*cy),
            Bound::Ring { outer, .. } => outer.extent(),
            Bound::Hull(p) => p.iter().map(|(q, _)| q.norm()).fold(0.0, f64::max) * 2.0 + 1.0,
            Bound::Between { .. } => 1e6,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn qbfs_axis_values() {
        // Q_m(0): 1, 13/√19, √(2/95)·29, √(2/2545)·207
        let q = |m: usize, x: f64| Qbfs { norm_radius: 1.0, coeffs: (0..=m).map(|i| if i == m { 1.0 } else { 0.0 }).collect() }.sum(x);
        assert!((q(0, 0.3) - 1.0).abs() < 1e-14);
        assert!((q(1, 0.0) - 13.0 / 19f64.sqrt()).abs() < 1e-12);
        assert!((q(1, 0.5) - (13.0 - 8.0) / 19f64.sqrt()).abs() < 1e-12);
        assert!((q(2, 0.0) - (2.0f64 / 95.0).sqrt() * 29.0).abs() < 1e-12);
        assert!((q(3, 0.0) - (2.0f64 / 2545.0).sqrt() * 207.0).abs() < 1e-12);
    }
    #[test]
    fn radial_derivative_matches_numeric() {
        let s = Shape::general(8.74574, -0.67064, vec![1e-5], vec![0.0, 1e-4], Some(Qbfs { norm_radius: 13.0, coeffs: vec![-0.4128, -0.0987, 0.02686, -0.01425, 0.00255, -0.0006] }), false);
        for r in [0.5f64, 3.0, 7.0, 11.0] {
            let h = 1e-6;
            let num = (s.sag(r + h, 0.0) - s.sag(r - h, 0.0)) / (2.0 * h);
            let (gx, _) = s.sag_grad(r, 0.0);
            assert!((num - gx).abs() < 1e-6, "r={r}: {num} vs {gx}");
        }
    }
}
