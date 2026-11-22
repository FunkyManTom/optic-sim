// File parsing for part import: zip bundles, Zemax .zmx, STEP (via OpenCascade WASM),
// spreadsheets/CSV of measured transmission.
import { unzipSync, strFromU8 } from "fflate";
import type { MeshSpec, StackSurface } from "./types";
import { stackSag } from "./geom";

export interface InFile { name: string; bytes: Uint8Array }

export function expandFiles(files: InFile[]): InFile[] {
  const out: InFile[] = [];
  for (const f of files) {
    if (/\.zip$/i.test(f.name)) {
      const z = unzipSync(f.bytes);
      for (const [n, b] of Object.entries(z)) if (!n.endsWith("/")) out.push({ name: n.split("/").pop()!, bytes: b });
    } else out.push(f);
  }
  return out;
}

export function decodeText(b: Uint8Array): string {
  if (b[0] === 0xff && b[1] === 0xfe) return new TextDecoder("utf-16le").decode(b.subarray(2));
  if (b[0] === 0xfe && b[1] === 0xff) return new TextDecoder("utf-16be").decode(b.subarray(2));
  return new TextDecoder("utf-8").decode(b).replace(/^﻿/, "");
}

// ---------------------------------------------------------------- STEP via occt-import-js
type Occt = { ReadStepFile: (b: Uint8Array, p: unknown) => { success: boolean; meshes: { name: string; attributes: { position: { array: number[] } }; index: { array: number[] } }[] } };
let occtPromise: Promise<Occt> | null = null;
async function occt(): Promise<Occt> {
  if (!occtPromise) {
    occtPromise = (async () => {
      const [{ default: factory }, { default: wasmUrl }] = await Promise.all([
        import("occt-import-js"),
        import("occt-import-js/dist/occt-import-js.wasm?url"),
      ]);
      return (factory as (o: unknown) => Promise<Occt>)({ locateFile: () => wasmUrl });
    })();
  }
  return occtPromise;
}

export interface Solid { name: string; positions: Float32Array; indices: Uint32Array; bbox: [number[], number[]] }

export async function readStep(b: Uint8Array): Promise<Solid[]> {
  const o = await occt();
  const r = o.ReadStepFile(b, null);
  if (!r.success) throw new Error("STEP file could not be read");
  return r.meshes.map((m, i) => {
    const p = new Float32Array(m.attributes.position.array);
    const mn = [Infinity, Infinity, Infinity], mx = [-Infinity, -Infinity, -Infinity];
    for (let k = 0; k < p.length; k += 3) for (let a = 0; a < 3; a++) { mn[a] = Math.min(mn[a], p[k + a]); mx[a] = Math.max(mx[a], p[k + a]); }
    return { name: m.name || `Solid ${i + 1}`, positions: p, indices: new Uint32Array(m.index.array), bbox: [mn, mx] };
  });
}

// ---------------------------------------------------------------- registration
export interface Registration {
  /** STEP solids identified as lens bodies (drawn only; the optics come from the prescription) */
  lenses: number[];
  axis: 0 | 1 | 2;
  sign: 1 | -1;
  /** STEP coordinate along `axis` that maps to local z = 0 (for sign = +1; z = sign·(a − a0)) */
  a0: number;
  center: [number, number, number];
  note: string;
  ok: boolean;
}

type Span = { zmin: number; zmax: number; r: number; front: StackSurface; back: StackSurface };

/** Axial span and rim radius of surfaces i..j (element-local). */
function spanOf(s: StackSurface[]): Span {
  let zmin = Infinity, zmax = -Infinity, r = 0;
  for (const q of s) {
    const sg = stackSag(q, q.semi_diameter_mm) || 0;
    zmin = Math.min(zmin, q.z_mm, q.z_mm + sg);
    zmax = Math.max(zmax, q.z_mm, q.z_mm + sg);
    r = Math.max(r, q.semi_diameter_mm);
  }
  return { zmin, zmax, r, front: s[0], back: s[s.length - 1] };
}

/** Contiguous glass elements (cemented groups count as one element). */
function glassRuns(s: StackSurface[]): Span[] {
  const runs: Span[] = [];
  for (let i = 0; i < s.length; i++) {
    if (!s[i].material_after || s[i].mirror) continue;
    let j = i + 1;
    while (j < s.length && s[j].material_after) j++;
    if (j < s.length) runs.push(spanOf(s.slice(i, j + 1)));
    i = j;
  }
  return runs;
}

const ext = (s: Solid, k: number) => s.bbox[1][k] - s.bbox[0][k];

/** Does the solid intersect the line through `center` along `axis`? (Möller–Trumbore) */
function crossesAxis(s: Solid, axis: number, center: number[]): boolean {
  const o = [...center];
  o[axis] = -1e6;
  const d = [0, 0, 0];
  d[axis] = 1;
  const P = s.positions, I = s.indices;
  const v = (i: number) => [P[3 * i], P[3 * i + 1], P[3 * i + 2]];
  const sub = (a: number[], b: number[]) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
  const cross = (a: number[], b: number[]) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
  const dot = (a: number[], b: number[]) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
  for (let t = 0; t < I.length; t += 3) {
    const a = v(I[t]), e1 = sub(v(I[t + 1]), a), e2 = sub(v(I[t + 2]), a);
    const p = cross(d, e2), det = dot(e1, p);
    if (Math.abs(det) < 1e-12) continue;
    const sv = sub(o, a), u = dot(sv, p) / det;
    if (u < 0 || u > 1) continue;
    const q = cross(sv, e1), w = dot(d, q) / det;
    if (w < 0 || u + w > 1) continue;
    return true;
  }
  return false;
}

/** Solids that cross the optical axis cannot be mounts (they would block the beam). */
function onAxisSolids(solids: Solid[], axis: number, center: number[]): number[] {
  return solids.map((_, i) => i).filter((i) => crossesAxis(solids[i], axis, center));
}
const mid = (s: Solid, k: number) => (s.bbox[0][k] + s.bbox[1][k]) / 2;

/**
 * Place the CAD model relative to the prescription.
 * 1. Lens bodies: a solid whose axial thickness and radius match a glass element
 *    (single lens or cemented group) fixes axis, direction and axial offset.
 * 2. No lens bodies in the CAD file (common for mounted multi-element parts): the mount's
 *    symmetry axis (the housing is rotationally symmetric about it) is used and the lens
 *    stack is centred in the housing — flagged for the user to check.
 */
export function register(solids: Solid[], surfaces: StackSurface[]): Registration {
  const runs = surfaces.length ? glassRuns(surfaces) : [];
  const whole = surfaces.length ? spanOf(surfaces) : null;
  const cands = [...runs, ...(whole && runs.length > 1 ? [whole] : [])];
  let best: { i: number; ax: 0 | 1 | 2; run: Span; score: number } | null = null;
  solids.forEach((s, i) => {
    for (const ax of [0, 1, 2] as const) {
      const o = [0, 1, 2].filter((k) => k !== ax);
      for (const run of cands) {
        const score = Math.abs(ext(s, ax) - (run.zmax - run.zmin)) + Math.abs(ext(s, o[0]) / 2 - run.r) + Math.abs(ext(s, o[1]) / 2 - run.r);
        if (!best || score < best.score) best = { i, ax, run, score };
      }
    }
  });
  const b = best as { i: number; ax: 0 | 1 | 2; run: Span; score: number } | null;
  if (b && b.score < 0.6) {
    const s = solids[b.i], ax = b.ax, o = [0, 1, 2].filter((k) => k !== ax);
    const center = [0, 1, 2].map((k) => mid(s, k)) as [number, number, number];
    const lo = s.bbox[0][ax], hi = s.bbox[1][ax];
    const tol = 0.02 * (hi - lo) + 1e-3;
    const meanR = (end: number) => {
      let sum = 0, n = 0;
      for (let k = 0; k < s.positions.length; k += 3) {
        if (Math.abs(s.positions[k + ax] - end) < tol) {
          sum += Math.hypot(s.positions[k + o[0]] - center[o[0]], s.positions[k + o[1]] - center[o[1]]);
          n++;
        }
      }
      return n ? sum / n : Infinity;
    };
    const f = b.run.front, l = b.run.back;
    const frontPointy = (stackSag(f, f.semi_diameter_mm) || 0) > 1e-3;
    const backPointy = (stackSag(l, l.semi_diameter_mm) || 0) < -1e-3;
    const loPointy = meanR(lo) < 0.5 * b.run.r, hiPointy = meanR(hi) < 0.5 * b.run.r;
    let sign: 1 | -1 = 1;
    let note = `Lens body matched to the prescription (mismatch ${b.score.toFixed(3)} mm)`;
    if (frontPointy !== backPointy) {
      if (loPointy === frontPointy && hiPointy === backPointy) sign = 1;
      else if (loPointy === backPointy && hiPointy === frontPointy) sign = -1;
      else note += " — orientation ambiguous, check and flip if needed";
    } else note += " — symmetric element, orientation not determined; flip if needed";
    const a0 = sign === 1 ? lo - b.run.zmin : hi + b.run.zmin;
    // other solids that match glass elements on the same axis are lens bodies too
    const lenses = solids.map((q, i) => i).filter((i) => {
      const q = solids[i];
      return i === b.i || runs.some((run) => Math.abs(ext(q, ax) - (run.zmax - run.zmin)) + Math.abs(ext(q, o[0]) / 2 - run.r) + Math.abs(ext(q, o[1]) / 2 - run.r) < 0.6);
    });
    const extra = onAxisSolids(solids, ax, center).filter((i) => !lenses.includes(i));
    if (extra.length) note += `; ${extra.length} further solid(s) cross the optical axis and are treated as lens bodies (display only)`;
    return { lenses: [...lenses, ...extra], axis: ax, sign, a0, center, note: note + ".", ok: true };
  }
  // no lens bodies: use the housing (largest solid) symmetry axis
  const big = solids.reduce((m, s, i) => (ext(s, 0) * ext(s, 1) * ext(s, 2) > ext(solids[m], 0) * ext(solids[m], 1) * ext(solids[m], 2) ? i : m), 0);
  const H = solids[big];
  const sym = ([0, 1, 2] as const).map((ax) => {
    const o = [0, 1, 2].filter((k) => k !== ax);
    return { ax, asym: Math.abs(ext(H, o[0]) - ext(H, o[1])) / Math.max(ext(H, o[0]), ext(H, o[1])) };
  }).sort((a, c) => a.asym - c.asym)[0];
  const ax = sym.ax;
  const center = [0, 1, 2].map((k) => mid(H, k)) as [number, number, number];
  const zmid = whole ? (whole.zmin + whole.zmax) / 2 : 0;
  const a0 = center[ax] - zmid;
  const onAxis = onAxisSolids(solids, ax, center);
  let note = surfaces.length
    ? `No CAD solid matches a complete lens element. The mount is aligned to its symmetry axis and the lens stack is centred in it — compare with the drawing and use Axial offset / Flip axis if needed.`
    : "No prescription: the model is centred on its housing; local z = housing symmetry axis.";
  if (onAxis.length) note += ` ${onAxis.length} solid(s) cross the optical axis (partial lens bodies) and are treated as display only.`;
  return { lenses: onAxis, axis: ax, sign: 1, a0, center, note, ok: sym.asym < 0.03 };
}

/** Transform a STEP solid into element-local coordinates according to a registration. */
export function toLocalMesh(s: Solid, reg: Registration, name: string, role: "absorber" | "display", material: string): MeshSpec {
  const ax = reg.axis;
  // right-handed local frame: (x, y, z) from the two remaining STEP axes in cyclic order
  const xi = (ax + 1) % 3, yi = (ax + 2) % 3;
  const pos: number[] = new Array(s.positions.length);
  for (let k = 0; k < s.positions.length; k += 3) {
    const z = reg.sign * (s.positions[k + ax] - reg.a0);
    const x = reg.sign * (s.positions[k + xi] - reg.center[xi]); // flip x with z to keep handedness
    const y = s.positions[k + yi] - reg.center[yi];
    pos[k] = Math.round(x * 1e4) / 1e4;
    pos[k + 1] = Math.round(y * 1e4) / 1e4;
    pos[k + 2] = Math.round(z * 1e4) / 1e4;
  }
  return { name, role, material, positions: pos, indices: Array.from(s.indices) };
}

// ---------------------------------------------------------------- spreadsheets / CSV
export interface TransmissionData { wl_nm: number[]; t: number[]; title: string; thickness_mm: number | null; material: string | null; notes: string[] }

function cellRef(r: string): [number, number] {
  const m = /^([A-Z]+)(\d+)$/.exec(r)!;
  let c = 0;
  for (const ch of m[1]) c = c * 26 + ch.charCodeAt(0) - 64;
  return [Number(m[2]) - 1, c - 1];
}

/** Minimal XLSX reader: first worksheet, shared strings and numeric cells. */
export function readXlsx(b: Uint8Array): string[][] {
  const z = unzipSync(b);
  const ss: string[] = [];
  const dp = new DOMParser();
  if (z["xl/sharedStrings.xml"]) {
    const d = dp.parseFromString(strFromU8(z["xl/sharedStrings.xml"]), "application/xml");
    for (const si of Array.from(d.getElementsByTagName("si"))) ss.push(Array.from(si.getElementsByTagName("t")).map((t) => t.textContent ?? "").join(""));
  }
  const sheetName = Object.keys(z).filter((k) => /^xl\/worksheets\/sheet\d+\.xml$/.test(k)).sort()[0];
  if (!sheetName) throw new Error("no worksheet in the spreadsheet");
  const d = dp.parseFromString(strFromU8(z[sheetName]), "application/xml");
  const grid: string[][] = [];
  for (const c of Array.from(d.getElementsByTagName("c"))) {
    const v = c.getElementsByTagName("v")[0]?.textContent ?? c.getElementsByTagName("t")[0]?.textContent;
    if (v == null) continue;
    const [r, col] = cellRef(c.getAttribute("r")!);
    const val = c.getAttribute("t") === "s" ? ss[Number(v)] : v;
    (grid[r] ??= [])[col] = val;
  }
  return grid;
}

export function readDelimited(text: string): string[][] {
  return text.split(/\r?\n/).map((l) => l.split(/[\t,;]+|\s{2,}/).map((x) => x.trim()));
}

export function extractTransmission(grid: string[][], known: string[]): TransmissionData {
  const notes: string[] = [];
  const allText = grid.flat().filter((x) => x && isNaN(Number(x))).join(" | ");
  // columns: wavelength column = header contains "wavelength" (or first numeric column);
  // transmission column = header contains "transmi" (or the next numeric column)
  let wlCol = -1, tCol = -1, headerRow = -1;
  grid.forEach((row, r) => row?.forEach((v, c) => {
    if (typeof v !== "string") return;
    if (wlCol < 0 && /wavelength/i.test(v)) { wlCol = c; headerRow = r; }
    if (tCol < 0 && /transmi/i.test(v) && !/^uncoated|sample/i.test(v)) tCol = c;
  }));
  const numericRows = grid.map((row) => row?.map((v) => (v !== undefined && v !== "" && isFinite(Number(v)) ? Number(v) : NaN)) ?? []);
  if (wlCol < 0 || tCol < 0) {
    // fall back: first two mostly-numeric columns
    const counts: number[] = [];
    numericRows.forEach((r) => r.forEach((v, c) => { if (isFinite(v)) counts[c] = (counts[c] ?? 0) + 1; }));
    const cols = counts.map((n, c) => [n ?? 0, c]).filter(([n]) => n > 5).map(([, c]) => c);
    if (cols.length < 2) throw new Error("could not find wavelength / transmission columns");
    if (wlCol < 0) wlCol = cols[0];
    if (tCol < 0) tCol = cols.find((c) => c !== wlCol)!;
    notes.push("column headers not recognised; used the first two numeric columns");
  }
  const wl: number[] = [], t: number[] = [];
  numericRows.forEach((r, i) => {
    if (i <= headerRow) return;
    if (isFinite(r[wlCol]) && isFinite(r[tCol])) { wl.push(r[wlCol]); t.push(r[tCol]); }
  });
  if (wl.length < 2) throw new Error("no numeric transmission data found");
  // wavelength unit: µm if values are small
  if (Math.max(...wl) < 30) { for (let i = 0; i < wl.length; i++) wl[i] *= 1000; notes.push("wavelengths interpreted as µm"); }
  const th = /(\d+(?:\.\d+)?)\s*mm\s*thick/i.exec(allText);
  const material = known.find((k) => new RegExp(`(^|[^A-Za-z0-9-])${k.replace(/[-/\\^$*+?.()|[\]{}]/g, "\\$&")}([^A-Za-z0-9-]|$)`, "i").test(allText)) ?? null;
  const title = grid.flat().find((x) => typeof x === "string" && /transmi/i.test(x) && x.length > 15) ?? "transmission data";
  return { wl_nm: wl, t, title, thickness_mm: th ? Number(th[1]) : null, material, notes };
}
