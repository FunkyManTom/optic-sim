//! Triangle meshes (e.g. tessellated STEP mounts) used as perfectly absorbing obstructions.
//! Ray queries use a bounding-volume hierarchy (binned median split) and Möller–Trumbore.

use crate::math::Vec3;

#[derive(Clone, Copy, Debug)]
struct Aabb {
    lo: Vec3,
    hi: Vec3,
}

impl Aabb {
    fn empty() -> Aabb {
        Aabb { lo: Vec3::new(f64::MAX, f64::MAX, f64::MAX), hi: Vec3::new(f64::MIN, f64::MIN, f64::MIN) }
    }
    fn grow(&mut self, p: Vec3) {
        self.lo = Vec3::new(self.lo.x.min(p.x), self.lo.y.min(p.y), self.lo.z.min(p.z));
        self.hi = Vec3::new(self.hi.x.max(p.x), self.hi.y.max(p.y), self.hi.z.max(p.z));
    }
    fn merge(&mut self, o: &Aabb) {
        self.grow(o.lo);
        self.grow(o.hi);
    }
    /// Slab test; returns entry distance if hit before `tmax`.
    #[inline]
    fn hit(&self, o: Vec3, inv: Vec3, tmax: f64) -> Option<f64> {
        let mut t0: f64 = 0.0;
        let mut t1 = tmax;
        for (lo, hi, oo, ii) in [(self.lo.x, self.hi.x, o.x, inv.x), (self.lo.y, self.hi.y, o.y, inv.y), (self.lo.z, self.hi.z, o.z, inv.z)] {
            let (mut a, mut b) = ((lo - oo) * ii, (hi - oo) * ii);
            if a > b {
                std::mem::swap(&mut a, &mut b);
            }
            if a.is_nan() || b.is_nan() {
                continue; // ray parallel and inside slab (0 * inf)
            }
            t0 = t0.max(a);
            t1 = t1.min(b);
            if t0 > t1 {
                return None;
            }
        }
        Some(t0)
    }
}

#[derive(Clone, Debug)]
enum Node {
    Leaf { bb: Aabb, start: usize, count: usize },
    Inner { bb: Aabb, left: usize, right: usize },
}

#[derive(Clone, Debug)]
pub struct Mesh {
    pub name: String,
    tris: Vec<[Vec3; 3]>,
    nodes: Vec<Node>,
    pub center: Vec3,
    pub radius: f64,
}

impl Mesh {
    /// `positions`: flat xyz (mm), `indices`: triangle vertex indices.
    pub fn new(name: &str, positions: &[f32], indices: &[u32]) -> Result<Mesh, String> {
        let nv = positions.len() / 3;
        let v = |i: u32| -> Result<Vec3, String> {
            let i = i as usize;
            if i >= nv {
                return Err(format!("mesh '{name}': index {i} out of range"));
            }
            Ok(Vec3::new(positions[3 * i] as f64, positions[3 * i + 1] as f64, positions[3 * i + 2] as f64))
        };
        let mut tris = Vec::with_capacity(indices.len() / 3);
        for t in indices.chunks_exact(3) {
            tris.push([v(t[0])?, v(t[1])?, v(t[2])?]);
        }
        if tris.is_empty() {
            return Err(format!("mesh '{name}' has no triangles"));
        }
        let mut bb = Aabb::empty();
        for t in &tris {
            t.iter().for_each(|p| bb.grow(*p));
        }
        let center = (bb.lo + bb.hi) * 0.5;
        let radius = (bb.hi - bb.lo).norm() * 0.5;
        let mut m = Mesh { name: name.into(), tris, nodes: vec![], center, radius };
        let n = m.tris.len();
        m.build(0, n);
        Ok(m)
    }

    /// Mesh from explicit triangles (generated geometry, full f64 precision).
    pub fn from_tris(name: &str, tris: Vec<[Vec3; 3]>) -> Result<Mesh, String> {
        if tris.is_empty() {
            return Err(format!("mesh '{name}' has no triangles"));
        }
        let mut bb = Aabb::empty();
        for t in &tris {
            t.iter().for_each(|p| bb.grow(*p));
        }
        let center = (bb.lo + bb.hi) * 0.5;
        let radius = (bb.hi - bb.lo).norm() * 0.5;
        let mut m = Mesh { name: name.into(), tris, nodes: vec![], center, radius };
        let n = m.tris.len();
        m.build(0, n);
        Ok(m)
    }

    fn bounds(&self, s: usize, e: usize) -> Aabb {
        let mut bb = Aabb::empty();
        for t in &self.tris[s..e] {
            t.iter().for_each(|p| bb.grow(*p));
        }
        bb
    }

    fn build(&mut self, s: usize, e: usize) -> usize {
        let bb = self.bounds(s, e);
        let idx = self.nodes.len();
        if e - s <= 4 {
            self.nodes.push(Node::Leaf { bb, start: s, count: e - s });
            return idx;
        }
        self.nodes.push(Node::Leaf { bb, start: s, count: 0 }); // placeholder
        let ext = bb.hi - bb.lo;
        let axis = if ext.x >= ext.y && ext.x >= ext.z { 0 } else if ext.y >= ext.z { 1 } else { 2 };
        let key = |t: &[Vec3; 3]| {
            let c = (t[0] + t[1] + t[2]) / 3.0;
            [c.x, c.y, c.z][axis]
        };
        self.tris[s..e].sort_by(|a, b| key(a).partial_cmp(&key(b)).unwrap_or(std::cmp::Ordering::Equal));
        let mid = (s + e) / 2;
        let l = self.build(s, mid);
        let r = self.build(mid, e);
        let mut nb = Aabb::empty();
        for c in [l, r] {
            match &self.nodes[c] {
                Node::Leaf { bb, .. } | Node::Inner { bb, .. } => nb.merge(bb),
            }
        }
        self.nodes[idx] = Node::Inner { bb: nb, left: l, right: r };
        idx
    }

    /// Nearest intersection (t > tmin, t < tmax) of o + t d with the mesh (local coords).
    pub fn intersect(&self, o: Vec3, d: Vec3, tmin: f64, tmax: f64) -> Option<(f64, Vec3)> {
        let inv = Vec3::new(1.0 / d.x, 1.0 / d.y, 1.0 / d.z);
        let mut best = tmax;
        let mut nrm = Vec3::ZERO;
        let mut stack = [0usize; 64];
        let mut sp = 1;
        stack[0] = 0;
        while sp > 0 {
            sp -= 1;
            match &self.nodes[stack[sp]] {
                Node::Leaf { bb, start, count } => {
                    if bb.hit(o, inv, best).is_none() {
                        continue;
                    }
                    for t in &self.tris[*start..start + count] {
                        if let Some(tt) = tri_hit(o, d, t) {
                            if tt > tmin && tt < best {
                                best = tt;
                                nrm = (t[1] - t[0]).cross(t[2] - t[0]).normalize();
                            }
                        }
                    }
                }
                Node::Inner { bb, left, right } => {
                    if bb.hit(o, inv, best).is_none() || sp + 2 > stack.len() {
                        continue;
                    }
                    stack[sp] = *left;
                    stack[sp + 1] = *right;
                    sp += 2;
                }
            }
        }
        if best < tmax { Some((best, nrm)) } else { None }
    }
}

#[inline]
fn tri_hit(o: Vec3, d: Vec3, t: &[Vec3; 3]) -> Option<f64> {
    let e1 = t[1] - t[0];
    let e2 = t[2] - t[0];
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-14 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - t[0];
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    Some(e2.dot(q) * inv)
}
