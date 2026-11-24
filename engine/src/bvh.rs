//! Bounding-volume hierarchy over the elements' bounding spheres, used by `World::nearest`
//! to avoid testing every element for every ray segment.
//!
//! Axis-aligned boxes around the spheres, median split along the longest axis of the
//! centroids, up to four elements per leaf (2, 4 and 8 measured on the stress table tiled
//! 1×/2×/4×: 4 and 8 are equal within noise and both beat 2 and the linear scan). Traversal visits the nearer child first and skips nodes
//! whose entry distance exceeds the best hit so far.

use crate::math::Vec3;

#[derive(Clone, Debug)]
pub struct Node {
    pub lo: [f64; 3],
    pub hi: [f64; 3],
    /// Leaf: first item index; inner node: index of the left child (right = left + 1).
    pub first: u32,
    /// Number of items (0 = inner node).
    pub count: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Bvh {
    pub nodes: Vec<Node>,
    /// Element indices referenced by the leaves.
    pub items: Vec<u32>,
}

const LEAF: usize = 4;

impl Bvh {
    /// `spheres`: (centre, radius) per element.
    pub fn build(spheres: &[(Vec3, f64)]) -> Bvh {
        let mut b = Bvh { nodes: vec![], items: (0..spheres.len() as u32).collect() };
        if spheres.is_empty() {
            return b;
        }
        b.nodes.push(Node { lo: [0.0; 3], hi: [0.0; 3], first: 0, count: 0 });
        b.split(0, 0, spheres.len(), spheres);
        b
    }

    fn split(&mut self, node: usize, start: usize, end: usize, sp: &[(Vec3, f64)]) {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        let (mut clo, mut chi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for &i in &self.items[start..end] {
            let (c, r) = sp[i as usize];
            let c = c.to_array();
            for a in 0..3 {
                // a relative pad keeps rays grazing a box face conservative
                let pad = r * 1e-9 + 1e-9;
                lo[a] = lo[a].min(c[a] - r - pad);
                hi[a] = hi[a].max(c[a] + r + pad);
                clo[a] = clo[a].min(c[a]);
                chi[a] = chi[a].max(c[a]);
            }
        }
        self.nodes[node].lo = lo;
        self.nodes[node].hi = hi;
        let n = end - start;
        if n <= LEAF {
            self.nodes[node].first = start as u32;
            self.nodes[node].count = n as u32;
            return;
        }
        let axis = (0..3).max_by(|&a, &b| (chi[a] - clo[a]).total_cmp(&(chi[b] - clo[b]))).unwrap();
        self.items[start..end].sort_by(|&x, &y| sp[x as usize].0.to_array()[axis].total_cmp(&sp[y as usize].0.to_array()[axis]).then(x.cmp(&y)));
        let mid = start + n / 2;
        let left = self.nodes.len();
        self.nodes.push(Node { lo: [0.0; 3], hi: [0.0; 3], first: 0, count: 0 });
        self.nodes.push(Node { lo: [0.0; 3], hi: [0.0; 3], first: 0, count: 0 });
        self.nodes[node].first = left as u32;
        self.nodes[node].count = 0;
        self.split(left, start, mid, sp);
        self.split(left + 1, mid, end, sp);
    }

    /// Entry distance of the ray into a node's box (None if missed or behind).
    #[inline]
    pub fn enter(n: &Node, o: [f64; 3], inv: [f64; 3]) -> Option<f64> {
        let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
        for a in 0..3 {
            let ta = (n.lo[a] - o[a]) * inv[a];
            let tb = (n.hi[a] - o[a]) * inv[a];
            // NaN (origin on a slab plane of a parallel ray) is ignored by min/max: conservative
            t0 = t0.max(ta.min(tb));
            t1 = t1.min(ta.max(tb));
        }
        if t1 >= t0.max(0.0) { Some(t0.max(0.0)) } else { None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_element_reachable_once() {
        let sp: Vec<(Vec3, f64)> = (0..37).map(|i| (Vec3::new((i * 7 % 11) as f64 * 30.0, (i * 3 % 5) as f64 * 40.0, 0.0), 5.0 + i as f64 % 3.0)).collect();
        let b = Bvh::build(&sp);
        let mut seen = vec![0; sp.len()];
        for n in b.nodes.iter().filter(|n| n.count > 0) {
            for &i in &b.items[n.first as usize..(n.first + n.count) as usize] {
                seen[i as usize] += 1;
                let (c, r) = sp[i as usize];
                for (a, ca) in c.to_array().iter().enumerate() {
                    assert!(n.lo[a] <= ca - r && n.hi[a] >= ca + r, "sphere inside its leaf box");
                }
            }
        }
        assert!(seen.iter().all(|&k| k == 1));
    }
}
