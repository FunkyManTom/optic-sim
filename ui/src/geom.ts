// Element geometry for drawing: local cross-sections in the (x, z) plane (y = 0) and the
// element-local → world transform (identical to engine/src/math.rs Frame::from_pose).
import type { Element } from "./types";

export type V3 = [number, number, number];
export type M3 = [V3, V3, V3]; // rows

const mul = (a: M3, b: M3): M3 =>
  [0, 1, 2].map((i) => [0, 1, 2].map((j) => a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j])) as M3;
const rx = (a: number): M3 => [[1, 0, 0], [0, Math.cos(a), -Math.sin(a)], [0, Math.sin(a), Math.cos(a)]];
const rz = (a: number): M3 => [[Math.cos(a), -Math.sin(a), 0], [Math.sin(a), Math.cos(a), 0], [0, 0, 1]];
const BASE: M3 = [[0, 0, 1], [1, 0, 0], [0, 1, 0]]; // columns: local x→Y, y→Z, z→X
const D = Math.PI / 180;

export function rotation(e: { yaw: number; pitch: number; roll: number }): M3 {
  return mul(mul(mul(rz(e.yaw * D), BASE), rx(-e.pitch * D)), rz(e.roll * D));
}
export function toWorld(e: Element, p: V3, r: M3 = rotation(e)): V3 {
  return [0, 1, 2].map((i) => r[i][0] * p[0] + r[i][1] * p[1] + r[i][2] * p[2] + e.position[i]) as V3;
}
export function toLocal(e: Element, w: V3, r: M3 = rotation(e)): V3 {
  const d = [w[0] - e.position[0], w[1] - e.position[1], w[2] - e.position[2]];
  return [0, 1, 2].map((j) => r[0][j] * d[0] + r[1][j] * d[1] + r[2][j] * d[2]) as V3;
}

/** Forbes Q-bfs sum Σ aₘ Qₘ(x) (recurrence + Clenshaw; mirrors engine/src/geometry.rs). */
export function qbfsSum(cs: number[], x: number): number {
  let m = cs.length - 1;
  while (m >= 0 && cs[m] === 0) m--;
  if (m < 0) return 0;
  const f = new Array(m + 1).fill(0), g = new Array(m + 1).fill(0), h = new Array(m + 1).fill(0);
  f[0] = 2; g[0] = -0.5;
  if (m >= 1) f[1] = Math.sqrt(19) / 2;
  for (let n = 0; n <= m; n++) {
    if (n >= 2) f[n] = Math.sqrt(n * (n + 1) + 3 - g[n - 1] ** 2 - h[n - 2] ** 2);
    h[n] = -(n + 2) * (n + 1) / (2 * f[n]);
    if (n >= 1) g[n] = -(1 + g[n - 1] * h[n - 1]) / f[n];
  }
  const b = new Array(m + 1).fill(0);
  b[m] = cs[m] / f[m];
  if (m >= 1) b[m - 1] = (cs[m - 1] - g[m - 1] * b[m]) / f[m - 1];
  for (let i = m - 2; i >= 0; i--) b[i] = (cs[i] - g[i] * b[i + 1] - h[i] * b[i + 2]) / f[i];
  const p = 2 - 4 * x, al = new Array(m + 2).fill(0);
  al[m] = b[m];
  if (m >= 1) al[m - 1] = b[m - 1] + p * al[m];
  for (let i = m - 2; i >= 0; i--) al[i] = b[i] + p * al[i + 1] - al[i + 2];
  return m > 0 ? 2 * (al[0] + al[1]) : 2 * al[0];
}

/** Sag of an imported surface (conic + even + odd polynomial + Forbes Q-bfs). */
export function stackSag(q: { radius_mm: number; conic: number; asph: number[]; odd_asph?: number[]; qbfs?: { norm_radius: number; coeffs: number[] } | null }, r: number): number {
  let z = sag(q.radius_mm, q.conic, q.asph, r);
  (q.odd_asph ?? []).forEach((b, j) => { z += b * Math.pow(Math.abs(r), j + 1); });
  if (q.qbfs) {
    const flat = !isFinite(q.radius_mm) || Math.abs(q.radius_mm) > 1e12;
    const c = flat ? 0 : 1 / q.radius_mm, k = flat ? 0 : q.conic;
    const x = (r / q.qbfs.norm_radius) ** 2;
    const phi = Math.sqrt((1 - k * c * c * r * r) / Math.max(1e-300, 1 - (1 + k) * c * c * r * r));
    z += x * (1 - x) * phi * qbfsSum(q.qbfs.coeffs, x);
  }
  return z;
}

export function sag(R: number, k: number, asph: number[], r: number): number {
  if (!isFinite(R) || Math.abs(R) > 1e12) {
    let z = 0, rp = r ** 4;
    for (const a of asph) { z += a * rp; rp *= r * r; }
    return z;
  }
  const c = 1 / R;
  const arg = 1 - (1 + k) * c * c * r * r;
  if (arg < 0) return NaN;
  let z = (c * r * r) / (1 + Math.sqrt(arg));
  let rp = r ** 4;
  for (const a of asph) { z += a * rp; rp *= r * r; }
  return z;
}

export type Poly = { pts: [number, number][]; role: "glass" | "metal" | "absorber" | "detector" | "source" | "optic" | "line" | "coat" | "mount"; closed: boolean };

/** 2D convex hull (monotone chain). */
export function hull(points: [number, number][]): [number, number][] {
  const p = [...points].sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  if (p.length < 3) return p;
  const cross = (o: number[], a: number[], b: number[]) => (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
  const lo: [number, number][] = [], up: [number, number][] = [];
  for (const q of p) { while (lo.length >= 2 && cross(lo[lo.length - 2], lo[lo.length - 1], q) <= 0) lo.pop(); lo.push(q); }
  for (const q of [...p].reverse()) { while (up.length >= 2 && cross(up[up.length - 2], up[up.length - 1], q) <= 0) up.pop(); up.push(q); }
  return [...lo.slice(0, -1), ...up.slice(0, -1)];
}

const outlineCache = new WeakMap<object, Poly[]>();

const N = 40;
function profile(R: number, k: number, asph: number[], z0: number, a: number, x0 = 0, cyl = false): [number, number][] {
  const out: [number, number][] = [];
  for (let i = 0; i <= N; i++) {
    const x = x0 - a + (2 * a * i) / N;
    out.push([x, z0 + (cyl ? 0 : sag(R, k, asph, x))]);
  }
  return out;
}

function stackProfile(q: Parameters<typeof stackSag>[0] & { z_mm: number }, a: number): [number, number][] {
  const out: [number, number][] = [];
  const n = 2 * N;
  for (let i = 0; i <= n; i++) {
    const x = -a + (2 * a * i) / n;
    out.push([x, q.z_mm + stackSag(q, x)]);
  }
  return out;
}

/** Cross-section polygons in element-local (x, z). Cached per (immutable) element object. */
export function outline(e: Element): Poly[] {
  let v = outlineCache.get(e);
  if (!v) { v = outlineRaw(e); outlineCache.set(e, v); }
  return v;
}

function outlineRaw(e: Element): Poly[] {
  switch (e.kind) {
    case "assembly": {
      const out: Poly[] = [];
      const S = e.surfaces;
      for (let i = 0; i < S.length; i++) {
        if (S[i].mirror) out.push({ pts: stackProfile(S[i], S[i].semi_diameter_mm), role: "coat", closed: false });
        if (!S[i].material_after || i + 1 >= S.length) continue;
        let j = i + 1;
        while (j < S.length && S[j].material_after) j++;
        if (j >= S.length) break;
        // each pair of consecutive surfaces in the run is one glass polygon
        for (let k = i; k < j; k++) {
          const a = Math.max(S[k].semi_diameter_mm, S[k + 1].semi_diameter_mm);
          const f = stackProfile(S[k], Math.min(a, S[k].semi_diameter_mm));
          const b = stackProfile(S[k + 1], Math.min(a, S[k + 1].semi_diameter_mm)).reverse();
          out.push({ pts: [...f, ...b], role: "glass", closed: true });
        }
        i = j - 1;
      }
      for (const m of e.meshes) {
        const pts: [number, number][] = [];
        for (let k = 0; k < m.positions.length; k += 3) pts.push([m.positions[k], m.positions[k + 2]]);
        out.push({ pts: hull(pts), role: m.role === "absorber" ? "mount" : "line", closed: true });
      }
      return out;
    }
    case "lens": {
      const a = e.diameter_mm / 2, t = e.center_thickness_mm;
      const f = profile(e.r1_mm, e.k1, e.asph1, -t / 2, a, 0, e.cylindrical);
      const b = profile(e.r2_mm, e.k2, e.asph2, t / 2, a, 0, e.cylindrical).reverse();
      return [{ pts: [...f, ...b], role: "glass", closed: true }];
    }
    case "doublet": {
      const a = e.diameter_mm / 2, tot = e.t1_mm + e.t2_mm;
      const z1 = -tot / 2, z2 = z1 + e.t1_mm, z3 = z2 + e.t2_mm;
      const p1 = profile(e.r1_mm, 0, [], z1, a), p2 = profile(e.r2_mm, 0, [], z2, a), p3 = profile(e.r3_mm, 0, [], z3, a);
      return [
        { pts: [...p1, ...[...p2].reverse()], role: "glass", closed: true },
        { pts: [...p2, ...[...p3].reverse()], role: "glass", closed: true },
      ];
    }
    case "mirror": {
      const a = e.diameter_mm / 2, dx = e.decenter_mm[0];
      const f = profile(e.radius_mm, e.conic, [], 0, a, dx);
      return [
        { pts: [...f, [dx + a, e.thickness_mm], [dx, e.thickness_mm], [dx - a, e.thickness_mm]], role: "glass", closed: true },
        { pts: f, role: "coat", closed: false },
      ];
    }
    case "prism": {
      const h = (e.apex_angle_deg * D) / 2, l = e.leg_mm, xa = (2 / 3) * l * Math.cos(h);
      return [{ pts: [[xa, 0], [xa - l * Math.cos(h), -l * Math.sin(h)], [xa - l * Math.cos(h), l * Math.sin(h)]], role: "glass", closed: true }];
    }
    case "beamsplitter_cube": {
      const h = e.size_mm / 2;
      return [
        { pts: [[-h, -h], [h, -h], [h, h], [-h, h]], role: "glass", closed: true },
        { pts: [[-h, -h], [h, h]], role: "coat", closed: false },
      ];
    }
    case "grating": {
      const w = e.width_mm / 2;
      const back = e.reflective ? 3 : 1;
      return [
        { pts: [[-w, 0], [w, 0], [w, back], [-w, back]], role: e.reflective ? "metal" : "glass", closed: true },
        { pts: [[-w, 0], [w, 0]], role: "coat", closed: false },
      ];
    }
    case "waveplate": {
      const a = e.diameter_mm / 2, t = Math.max(e.thickness_mm, 0.8);
      return [{ pts: [[-a, -t / 2], [0, -t / 2], [a, -t / 2], [a, t / 2], [0, t / 2], [-a, t / 2]], role: "optic", closed: true }];
    }
    case "polarizer": {
      const a = e.diameter_mm / 2;
      return [{ pts: [[-a, -0.5], [0, -0.5], [a, -0.5], [a, 0.5], [0, 0.5], [-a, 0.5]], role: "optic", closed: true }];
    }
    case "aperture": {
      const o = e.outer_mm / 2;
      const h = e.hole.type === "circle" ? e.hole.diameter_mm / 2 : e.hole.width_mm / 2;
      return [
        { pts: [[-o, -0.5], [-h, -0.5], [-h, 0.5], [-o, 0.5]], role: "absorber", closed: true },
        { pts: [[h, -0.5], [o, -0.5], [o, 0.5], [h, 0.5]], role: "absorber", closed: true },
      ];
    }
    case "beam_tube": {
      // top view (local x–z): the two wall bands either side of the projected centreline
      const ri = e.inner_diameter_mm / 2, ro = ri + e.wall_mm;
      const st = tubeStations(e.segments, 3);
      const out: Poly[] = [];
      for (const side of [1, -1]) {
        const inner: [number, number][] = [], outer: [number, number][] = [];
        let n2: [number, number] = [1, 0];
        const nrm = (t: V3): [number, number] | null => { const l = Math.hypot(t[0], t[2]); return l > 1e-6 ? [t[2] / l, -t[0] / l] : null; };
        st.forEach((p) => {
          n2 = nrm(p.t) ?? n2;
          let k = 1;
          let n: [number, number] = n2;
          const a = p.tIn && nrm(p.tIn);
          if (a) {
            // mitre joint: offset along the bisector, scaled to keep the wall thickness
            const b = [a[0] + n2[0], a[1] + n2[1]], bl = Math.hypot(b[0], b[1]);
            if (bl > 1e-6) { n = [b[0] / bl, b[1] / bl]; k = 1 / Math.max(0.2, n[0] * n2[0] + n[1] * n2[1]); }
          }
          inner.push([p.c[0] + side * k * ri * n[0], p.c[2] + side * k * ri * n[1]]);
          outer.push([p.c[0] + side * k * ro * n[0], p.c[2] + side * k * ro * n[1]]);
        });
        out.push({ pts: [...inner, ...outer.reverse()], role: "absorber", closed: true });
      }
      return out;
    }
    case "beam_displacer":
    case "nonlinear_crystal": {
      const w = e.width_mm / 2, l = e.length_mm / 2;
      return [{ pts: [[-w, -l], [w, -l], [w, l], [-w, l]], role: "glass", closed: true }];
    }
    case "beam_dump": {
      const w = e.width_mm / 2;
      return [{ pts: [[-w, 0], [w, 0], [w, e.depth_mm], [-w, e.depth_mm]], role: "absorber", closed: true }];
    }
    case "detector": {
      const w = e.width_mm / 2;
      return [
        { pts: [[-w, 0], [w, 0], [w, 1.5], [-w, 1.5]], role: e.transparent ? "line" : "detector", closed: true },
      ];
    }
    case "laser_source":
      return [{ pts: [[-7, -45], [7, -45], [7, 0], [-7, 0]], role: "source", closed: true }];
    case "extended_source": {
      const r = 6;
      const pts: [number, number][] = [];
      for (let i = 0; i <= 24; i++) pts.push([r * Math.cos((i / 24) * 2 * Math.PI), -r + r * Math.sin((i / 24) * 2 * Math.PI)]);
      return [{ pts, role: "source", closed: true }];
    }
  }
}

/** Vertical extent (local y half-height) for 3D extrusion of non-round elements. */
export function halfHeight(e: Element): number {
  switch (e.kind) {
    case "prism": return e.height_mm / 2;
    case "beamsplitter_cube": return e.size_mm / 2;
    case "grating": return e.height_mm / 2;
    case "aperture": return e.outer_mm / 2;
    case "beam_dump": return e.height_mm / 2;
    case "beam_tube": return e.inner_diameter_mm / 2 + e.wall_mm;
    case "beam_displacer": return e.height_mm / 2;
    case "nonlinear_crystal": return e.height_mm / 2;
    case "detector": return e.height_mm / 2;
    case "laser_source": return 7;
    case "assembly": return Math.max(5, ...e.surfaces.map((q) => q.semi_diameter_mm));
    case "extended_source": return 6;
    default: return 12.7;
  }
}

export function isRound(e: Element): boolean {
  return ["lens", "doublet", "mirror", "waveplate", "polarizer", "assembly"].includes(e.kind) && !(e.kind === "lens" && e.cylindrical) && !(e.kind === "mirror" && (e.decenter_mm[0] !== 0 || e.decenter_mm[1] !== 0));
}

type TubeSeg = Extract<Element, { kind: "beam_tube" }>["segments"][number];
export interface TubeStation { c: V3; t: V3; u: V3; v: V3; s: number; mitre?: V3; tIn?: V3 }

const vadd = (a: V3, b: V3, k = 1): V3 => [a[0] + k * b[0], a[1] + k * b[1], a[2] + k * b[2]];
const vcross = (a: V3, b: V3): V3 => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
const vdot = (a: V3, b: V3) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
function vrot(x: V3, k: V3, a: number): V3 {
  const s = Math.sin(a), c = Math.cos(a), kx = vcross(k, x), d = vdot(k, x) * (1 - c);
  return [x[0] * c + kx[0] * s + k[0] * d, x[1] * c + kx[1] * s + k[1] * d, x[2] * c + kx[2] * s + k[2] * d];
}

/** Centreline of a beam tube with parallel-transported cross-section axes (mirrors
 *  engine/src/tube.rs); bends are sampled every `stepDeg`. A mitred corner (radius 0) yields a
 *  station with `mitre` = the joint-plane normal and `tIn` = the incoming direction. */
export function tubeStations(segs: TubeSeg[], stepDeg = 3): TubeStation[] {
  let st: TubeStation = { c: [0, 0, 0], t: [0, 0, 1], u: [1, 0, 0], v: [0, 1, 0], s: 0 };
  const out = [st];
  for (const g of segs) {
    if (g.type === "straight") {
      st = { c: vadd(st.c, st.t, g.length_mm), t: st.t, u: st.u, v: st.v, s: st.s + g.length_mm };
      out.push(st);
      continue;
    }
    const a = (g.toward_deg ?? 0) * D;
    const n: V3 = vadd(vadd([0, 0, 0], st.u, Math.cos(a)), st.v, Math.sin(a));
    const k = vcross(st.t, n);
    const total = Math.abs(g.angle_deg) * D;
    if (g.radius_mm === 0) {
      const tIn = st.t, tOut = vrot(st.t, k, total);
      const m0 = vadd(tIn, tOut), ml = Math.hypot(...m0);
      const last = out[out.length - 1];
      last.mitre = [m0[0] / ml, m0[1] / ml, m0[2] / ml];
      last.tIn = tIn;
      st = { c: st.c, t: tOut, u: vrot(st.u, k, total), v: vrot(st.v, k, total), s: st.s };
      last.t = tOut; last.u = st.u; last.v = st.v;
      continue;
    }
    const centre = vadd(st.c, n, g.radius_mm);
    const steps = Math.max(2, Math.ceil(Math.abs(g.angle_deg) / stepDeg));
    const s0 = st;
    for (let i = 1; i <= steps; i++) {
      const ang = (total * i) / steps;
      st = { c: vadd(centre, vrot(vadd(s0.c, centre, -1), k, ang)), t: vrot(s0.t, k, ang), u: vrot(s0.u, k, ang), v: vrot(s0.v, k, ang), s: s0.s + g.radius_mm * ang };
      out.push(st);
    }
  }
  return out;
}

/** Closed wall mesh of a beam tube in element-local coordinates (display resolution). */
export function tubeGeometry(e: Extract<Element, { kind: "beam_tube" }>, na = 48): { positions: Float32Array; indices: number[] } {
  const ri = e.inner_diameter_mm / 2, ro = ri + e.wall_mm;
  const st = tubeStations(e.segments, 3);
  const pos: number[] = [];
  const ring = (p: TubeStation, r: number) => {
    for (let j = 0; j < na; j++) {
      const a = (2 * Math.PI * j) / na;
      let q = vadd(vadd(p.c, p.u, r * Math.cos(a)), p.v, r * Math.sin(a));
      if (p.mitre) {
        // slide along the outgoing generator onto the joint plane; the incoming generator of the
        // same azimuth meets the plane at the same point (the mitre reflection equals the frame
        // rotation on the cross-section), so one ring serves both legs
        const d = vadd(q, p.c, -1);
        q = vadd(q, p.t, -vdot(d, p.mitre) / vdot(p.t, p.mitre));
      }
      pos.push(q[0], q[1], q[2]);
    }
  };
  st.forEach((p) => ring(p, ri));
  st.forEach((p) => ring(p, ro));
  const I = (k: number, j: number) => k * na + (j % na);
  const O = (k: number, j: number) => (st.length + k) * na + (j % na);
  const idx: number[] = [];
  const quad = (a: number, b: number, c: number, d: number) => idx.push(a, b, c, a, c, d);
  for (let k = 0; k + 1 < st.length; k++) {
    for (let j = 0; j < na; j++) {
      quad(I(k, j), I(k, j + 1), I(k + 1, j + 1), I(k + 1, j));
      quad(O(k, j), O(k + 1, j), O(k + 1, j + 1), O(k, j + 1));
    }
  }
  const L = st.length - 1;
  for (let j = 0; j < na; j++) {
    quad(I(0, j), O(0, j), O(0, j + 1), I(0, j + 1));
    quad(I(L, j), I(L, j + 1), O(L, j + 1), O(L, j));
  }
  return { positions: new Float32Array(pos), indices: idx };
}

/** Approximate CIE-ish colour for a vacuum wavelength (nm). IR shows dark red, UV violet-grey. */
export function wavelengthRGB(nm: number): [number, number, number] {
  let r = 0, g = 0, b = 0;
  if (nm < 380) return [0.55, 0.35, 0.75];
  if (nm < 440) { r = -(nm - 440) / 60; b = 1; }
  else if (nm < 490) { g = (nm - 440) / 50; b = 1; }
  else if (nm < 510) { g = 1; b = -(nm - 510) / 20; }
  else if (nm < 580) { r = (nm - 510) / 70; g = 1; }
  else if (nm < 645) { r = 1; g = -(nm - 645) / 65; }
  else if (nm <= 780) { r = 1; }
  else return [0.9, 0.25, 0.45]; // infrared: magenta-ish so it stays visible
  let f = 1;
  if (nm < 420) f = 0.3 + (0.7 * (nm - 380)) / 40;
  else if (nm > 700) f = 0.3 + (0.7 * (780 - nm)) / 80;
  return [r * f, g * f, b * f].map((v) => Math.pow(v, 0.8)) as [number, number, number];
}

export function fmt(v: number, digits = 3): string {
  if (!isFinite(v)) return v > 0 ? "∞" : "−∞";
  if (v === 0) return "0";
  const a = Math.abs(v);
  if (a >= 1e5 || a < 1e-3) return v.toExponential(digits - 1);
  const s = v.toPrecision(Math.max(digits, Math.floor(Math.log10(a)) + 1));
  return s.includes(".") ? s.replace(/0+$/, "").replace(/\.$/, "") : s;
}

export function fmtPower(w: number): string {
  const a = Math.abs(w);
  if (a === 0) return "0 W";
  if (a >= 1) return `${fmt(w, 4)} W`;
  if (a >= 1e-3) return `${fmt(w * 1e3, 4)} mW`;
  if (a >= 1e-6) return `${fmt(w * 1e6, 4)} µW`;
  return `${fmt(w * 1e9, 4)} nW`;
}
