// 2D optical-table top view: pan/zoom, drag to move (with snap onto beams), handle to rotate,
// rays + caustic overlay, and an annotation layer (focal points, waists, powers, safety
// markers) with collision-aware labels, a hover card and a measuring tool.
import { useEffect, useRef, useState } from "react";
import type { Element, SimResult } from "./types";
import { outline, rotation, toWorld, toLocal, wavelengthRGB, fmt, fmtPower } from "./geom";
import { KIND_LABEL } from "./presets";

export interface ViewPrefs {
  rays: boolean;
  ghostRays: boolean;
  envelope: boolean;
  envMag: number;
  focal: "off" | "selected" | "all";
  waists: boolean;
  powers: boolean;
  safety: boolean;
  labels: boolean;
  snap: boolean;
  beamSnap: boolean;
}

export const DEFAULT_PREFS: ViewPrefs = { rays: true, ghostRays: true, envelope: true, envMag: 5, focal: "selected", waists: true, powers: true, safety: true, labels: true, snap: true, beamSnap: true };

interface Props {
  elements: Element[];
  result: SimResult | null;
  selected: string | null;
  onSelect: (id: string | null) => void;
  onChange: (id: string, patch: Partial<Element>, commit: boolean) => void;
  prefs: ViewPrefs;
  dropPreset: (x: number, y: number) => void;
  /** Changing this number zooms the view to fit all elements. */
  fitKey?: number;
  /** Centre the view on a world point (and keep the zoom); `key` triggers it. */
  focus?: { x: number; y: number; key: number } | null;
  measure: boolean;
  onMeasureEnd: () => void;
  /** Element named in the current error message (outlined in red). */
  errorId?: string | null;
  theme?: "dark" | "light";
}

type View = { cx: number; cy: number; scale: number }; // world mm at canvas centre, px per mm
type P2 = [number, number];

const ROLE_STYLE: Record<string, [string, string]> = {
  glass: ["rgba(120,180,255,0.22)", "rgba(150,200,255,0.9)"],
  optic: ["rgba(200,160,255,0.25)", "rgba(210,180,255,0.9)"],
  metal: ["rgba(200,200,210,0.4)", "rgba(230,230,240,0.9)"],
  absorber: ["rgba(20,20,20,0.95)", "rgba(150,150,150,0.9)"],
  detector: ["rgba(60,200,120,0.35)", "rgba(80,230,140,0.95)"],
  source: ["rgba(255,170,60,0.3)", "rgba(255,190,90,0.95)"],
  line: ["rgba(80,230,140,0.08)", "rgba(80,230,140,0.7)"],
  coat: ["", "rgba(255,230,120,1)"],
  mount: ["rgba(90,90,100,0.35)", "rgba(150,150,165,0.8)"],
};

/** Kinds that sit in a beam with their axis along it (snapping onto a beam also aligns them). */
const INLINE = new Set(["lens", "doublet", "waveplate", "polarizer", "aperture", "detector", "nonlinear_crystal", "beam_displacer", "assembly", "beam_dump", "beamsplitter_cube", "beam_tube"]);

/** Canvas colours per UI theme. */
const PALETTES = {
  dark: { bg: "#0d1117", grid1: "rgba(255,255,255,0.03)", grid5: "rgba(255,255,255,0.05)", grid25: "rgba(255,255,255,0.18)", axes: "rgba(255,255,255,0.15)",
    fg: "#ffffff", text: "#cccccc", label: "rgba(220,220,220,0.8)", labelBg: "rgba(13,17,23,0.78)", arrow: "rgba(255,255,255,0.25)", arrowSel: "rgba(255,255,255,0.8)",
    focal: "#e3b341", focalLine: "rgba(227,179,65,0.45)", waist: "#ff7b72", power: "#7ee787", absorbed: "#a5a5b5", additive: true },
  light: { bg: "#ffffff", grid1: "rgba(0,0,0,0.035)", grid5: "rgba(0,0,0,0.06)", grid25: "rgba(0,0,0,0.25)", axes: "rgba(0,0,0,0.2)",
    fg: "#1f2328", text: "#3d444d", label: "rgba(31,35,40,0.85)", labelBg: "rgba(255,255,255,0.85)", arrow: "rgba(0,0,0,0.3)", arrowSel: "rgba(0,0,0,0.8)",
    focal: "#9a6700", focalLine: "rgba(154,103,0,0.5)", waist: "#cf222e", power: "#1a7f37", absorbed: "#59636e", additive: false },
};
/** Element outline styles per theme: [fill, stroke]. */
const ROLE_LIGHT: Record<string, [string, string]> = {
  glass: ["rgba(84,150,230,0.18)", "rgba(9,105,218,0.9)"],
  optic: ["rgba(130,80,223,0.15)", "rgba(130,80,223,0.9)"],
  metal: ["rgba(140,149,159,0.35)", "rgba(87,96,106,0.95)"],
  absorber: ["rgba(36,41,47,0.9)", "rgba(36,41,47,1)"],
  detector: ["rgba(26,127,55,0.25)", "rgba(26,127,55,0.95)"],
  source: ["rgba(188,76,0,0.2)", "rgba(188,76,0,0.95)"],
  line: ["rgba(26,127,55,0.06)", "rgba(26,127,55,0.7)"],
  coat: ["", "rgba(154,103,0,1)"],
  mount: ["rgba(110,119,129,0.3)", "rgba(87,96,106,0.8)"],
};

interface Label { ax: number; ay: number; text: string; color: string; prio: number; bold?: boolean; r?: number }

export default function TableView(p: Props) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [view, setView] = useState<View>({ cx: 150, cy: 0, scale: 2.5 });
  const drag = useRef<null | { mode: "pan" | "move" | "rotate"; id?: string; sx: number; sy: number; v0: View; pos0?: [number, number, number]; grab?: P2; moved?: boolean; button?: number; cands?: string[]; wasSel?: boolean }>(null);
  const [cursor, setCursor] = useState<P2 | null>(null);
  const [hover, setHover] = useState<{ id: string; sx: number; sy: number } | null>(null);
  const [size, setSize] = useState<P2>([800, 600]);
  const [snapHint, setSnapHint] = useState<[P2, P2] | null>(null); // highlighted beam segment while snapping
  const [mpts, setMpts] = useState<P2[]>([]); // measuring tool points (0–2)

  useEffect(() => {
    const el = canvasRef.current!.parentElement!;
    const ro = new ResizeObserver(() => setSize([el.clientWidth, el.clientHeight]));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  useEffect(() => { if (!p.measure) setMpts([]); }, [p.measure]);

  // zoom to fit all elements (on load of an example / file, or the F key)
  // the fit is repeated on canvas resizes until the user pans or zooms
  const lastFit = useRef<number | undefined>(undefined);
  const userMoved = useRef(false);
  useEffect(() => {
    if (p.fitKey === undefined || size[0] < 50) return;
    if (p.fitKey === lastFit.current && userMoved.current) return;
    if (p.fitKey !== lastFit.current) userMoved.current = false;
    lastFit.current = p.fitKey;
    let [x0, y0, x1, y1] = [Infinity, Infinity, -Infinity, -Infinity];
    for (const e of p.elements) {
      if (!e.enabled) continue;
      const r = rotation(e);
      for (const q of outline(e)) for (const [x, z] of q.pts) {
        const w = toWorld(e, [x, 0, z], r);
        x0 = Math.min(x0, w[0]); x1 = Math.max(x1, w[0]); y0 = Math.min(y0, w[1]); y1 = Math.max(y1, w[1]);
      }
    }
    if (!isFinite(x0)) return;
    const pad = 30;
    const scale = Math.min(2000, Math.max(0.05, Math.min(size[0] / (x1 - x0 + 2 * pad), size[1] / (y1 - y0 + 2 * pad))));
    setView({ cx: (x0 + x1) / 2, cy: (y0 + y1) / 2, scale });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.fitKey, size]);

  // centre on a requested point (e.g. a warning's location)
  useEffect(() => {
    if (!p.focus) return;
    userMoved.current = true;
    setView((v) => ({ cx: p.focus!.x, cy: p.focus!.y, scale: Math.max(v.scale, 2) }));
  }, [p.focus?.key]);

  const toScreen = (x: number, y: number, v = view): P2 => [size[0] / 2 + (x - v.cx) * v.scale, size[1] / 2 - (y - v.cy) * v.scale];
  const toWorldXY = (sx: number, sy: number, v = view): P2 => [v.cx + (sx - size[0] / 2) / v.scale, v.cy - (sy - size[1] / 2) / v.scale];

  /** Elements under a point, nearest first (inside an outline, near an edge or the origin). */
  const hitAll = (wx: number, wy: number): Element[] => {
    const tol = 6 / view.scale;
    const hits: [number, Element][] = [];
    for (const e of p.elements) {
      const r = rotation(e);
      let best = Infinity;
      for (const poly of outline(e)) {
        const pts = poly.pts.map(([x, z]) => toWorld(e, [x, 0, z], r));
        if (poly.closed && pts.length > 2) {
          let inside = false;
          for (let i = 0, j = pts.length - 1; i < pts.length; j = i++) {
            const [xi, yi] = pts[i], [xj, yj] = pts[j];
            if (yi > wy !== yj > wy && wx < ((xj - xi) * (wy - yi)) / (yj - yi) + xi) inside = !inside;
          }
          if (inside) best = 0;
        }
        // thin parts (lenses, plates, mirrors seen edge-on): accept clicks near any edge
        for (let i = 0; i + 1 < pts.length + (poly.closed ? 1 : 0); i++) {
          const a = pts[i], b = pts[(i + 1) % pts.length];
          const dx = b[0] - a[0], dy = b[1] - a[1];
          const l2 = dx * dx + dy * dy;
          const t = l2 > 0 ? Math.max(0, Math.min(1, ((wx - a[0]) * dx + (wy - a[1]) * dy) / l2)) : 0;
          best = Math.min(best, Math.hypot(wx - a[0] - t * dx, wy - a[1] - t * dy));
        }
      }
      best = Math.min(best, Math.hypot(e.position[0] - wx, e.position[1] - wy) - tol / 2);
      if (best < tol) hits.push([best, e]);
    }
    return hits.sort((a, b) => a[0] - b[0]).map((h) => h[1]);
  };

  const rotHandle = (e: Element): P2 => {
    const r = rotation(e);
    const reach = Math.max(18, ...outline(e).flatMap((q) => q.pts.map(([x, z]) => Math.hypot(x, z)))) + 10 / view.scale;
    const w = toWorld(e, [0, 0, reach], r);
    return [w[0], w[1]];
  };

  /** Main-beam polylines (chief rays of the laser caustics) in world XY. */
  const beamSegments = (): [P2, P2][] => {
    const out: [P2, P2][] = [];
    for (const c of p.result?.caustics ?? []) {
      const pts = c.path_points;
      for (let i = 0; i + 1 < pts.length; i++) {
        const a: P2 = [pts[i][0], pts[i][1]], b: P2 = [pts[i + 1][0], pts[i + 1][1]];
        if (Math.hypot(b[0] - a[0], b[1] - a[1]) > 1e-6) out.push([a, b]);
      }
    }
    return out;
  };

  /** Points the measuring tool snaps to: element origins, focal points, waists. */
  const snapTargets = (): P2[] => {
    const t: P2[] = p.elements.map((e) => [e.position[0], e.position[1]]);
    for (const q of p.result?.paraxial ?? []) for (const f of [...q.back_focus, ...q.front_focus]) if (f) t.push([f[0], f[1]]);
    for (const c of p.result?.caustics ?? []) for (const w of c.waists) t.push([w.pos[0], w.pos[1]]);
    return t;
  };
  const snapPoint = (wx: number, wy: number): P2 => {
    let best: P2 = [wx, wy];
    let bd = 8 / view.scale;
    for (const q of snapTargets()) {
      const d = Math.hypot(q[0] - wx, q[1] - wy);
      if (d < bd) { bd = d; best = q; }
    }
    return best;
  };

  useEffect(() => {
    const c = canvasRef.current!;
    const dpr = window.devicePixelRatio || 1;
    c.width = size[0] * dpr;
    c.height = size[1] * dpr;
    c.style.width = `${size[0]}px`;
    c.style.height = `${size[1]}px`;
    const g = c.getContext("2d")!;
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    const T = PALETTES[p.theme ?? "dark"];
    const FOCAL = T.focal, WAIST = T.waist;
    g.fillStyle = T.bg;
    g.fillRect(0, 0, size[0], size[1]);
    const prefs = p.prefs;
    const labels: Label[] = [];

    // grid: 1 mm/5 mm/25 mm (breadboard pitch) depending on zoom
    const [x0, y1] = toWorldXY(0, 0);
    const [x1, y0] = toWorldXY(size[0], size[1]);
    const drawGrid = (step: number, color: string, dots = false) => {
      if (step * view.scale < 6) return;
      g.strokeStyle = color;
      g.fillStyle = color;
      g.lineWidth = 1;
      g.beginPath();
      for (let x = Math.ceil(x0 / step) * step; x <= x1; x += step) {
        if (dots) {
          for (let y = Math.ceil(y0 / step) * step; y <= y1; y += step) {
            const [sx, sy] = toScreen(x, y);
            g.moveTo(sx + 1.6, sy);
            g.arc(sx, sy, 1.6, 0, 2 * Math.PI);
          }
        } else {
          const [sx] = toScreen(x, 0);
          g.moveTo(sx + 0.5, 0);
          g.lineTo(sx + 0.5, size[1]);
        }
      }
      if (!dots) {
        for (let y = Math.ceil(y0 / step) * step; y <= y1; y += step) {
          const [, sy] = toScreen(0, y);
          g.moveTo(0, sy + 0.5);
          g.lineTo(size[0], sy + 0.5);
        }
        g.stroke();
      } else g.fill();
    };
    drawGrid(1, T.grid1);
    drawGrid(5, T.grid5);
    drawGrid(25, T.grid25, true);
    g.strokeStyle = T.axes;
    g.beginPath();
    const [ax, ay] = toScreen(0, 0);
    g.moveTo(ax, 0); g.lineTo(ax, size[1]); g.moveTo(0, ay); g.lineTo(size[0], ay);
    g.stroke();

    // rays
    if (p.result && prefs.rays) {
      // additive blending on the dark table; plain alpha on the light one
      g.globalCompositeOperation = T.additive ? "lighter" : "source-over";
      g.lineWidth = 1;
      for (const s of p.result.segments) {
        if (!prefs.ghostRays && s[9] > 0) continue;
        const [r, gg, b] = wavelengthRGB(s[7]);
        const a = Math.min(1, 0.06 + 0.9 * Math.sqrt(Math.max(s[6], 0)));
        g.strokeStyle = `rgba(${(r * 255) | 0},${(gg * 255) | 0},${(b * 255) | 0},${a * (s[9] > 0 ? 0.6 : 0.85)})`;
        g.beginPath();
        const [a1, b1] = toScreen(s[0], s[1]);
        const [a2, b2] = toScreen(s[3], s[4]);
        g.moveTo(a1, b1);
        g.lineTo(a2, b2);
        g.stroke();
      }
      g.globalCompositeOperation = "source-over";
    }

    // Gaussian caustic envelope (magnified)
    if (p.result && prefs.envelope) {
      for (const cst of p.result.caustics) {
        const sm = cst.samples;
        if (sm.length < 2) continue;
        const left: P2[] = [], right: P2[] = [];
        for (let i = 0; i < sm.length; i++) {
          const a = sm[Math.max(0, i - 1)].pos, b = sm[Math.min(sm.length - 1, i + 1)].pos;
          let dx = b[0] - a[0], dy = b[1] - a[1];
          const l = Math.hypot(dx, dy) || 1;
          dx /= l; dy /= l;
          const w = sm[i].wx * prefs.envMag;
          left.push(toScreen(sm[i].pos[0] - dy * w, sm[i].pos[1] + dx * w));
          right.push(toScreen(sm[i].pos[0] + dy * w, sm[i].pos[1] - dx * w));
        }
        g.fillStyle = "rgba(255,80,80,0.18)";
        g.strokeStyle = "rgba(255,110,110,0.8)";
        g.lineWidth = 1;
        g.beginPath();
        left.forEach(([x, y], i) => (i ? g.lineTo(x, y) : g.moveTo(x, y)));
        [...right].reverse().forEach(([x, y]) => g.lineTo(x, y));
        g.closePath();
        g.fill();
        g.stroke();
      }
    }

    // beam waists: dot + size label (x/y waists at the same place share one label)
    if (p.result && prefs.waists) {
      for (const cst of p.result.caustics) {
        const done: number[] = [];
        cst.waists.forEach((w, i) => {
          if (done.includes(i)) return;
          const twin = cst.waists.findIndex((o, j) => j !== i && !done.includes(j) && Math.hypot(o.pos[0] - w.pos[0], o.pos[1] - w.pos[1]) < 0.02 * Math.max(1, w.rayleigh_mm));
          done.push(i);
          const [sx, sy] = toScreen(w.pos[0], w.pos[1]);
          g.fillStyle = WAIST;
          g.beginPath(); g.arc(sx, sy, 3.5, 0, 2 * Math.PI); g.fill();
          const um = (v: number) => (v < 0.1 ? `${fmt(v * 1e3, 3)} µm` : `${fmt(v, 3)} mm`);
          let text = `w₀ ${um(w.w0_mm)}`;
          if (twin >= 0) {
            done.push(twin);
            const o = cst.waists[twin];
            if (Math.abs(o.w0_mm - w.w0_mm) > 0.02 * w.w0_mm) text = `w₀ ${um(w.w0_mm)} × ${um(o.w0_mm)}`;
          } else text += ` (${w.axis.startsWith("x") ? "horiz." : "vert."})`;
          if (w.medium !== "Air" && w.medium !== "Vacuum") text += ` in ${w.medium}`;
          labels.push({ ax: sx, ay: sy, text, color: WAIST, prio: 2, r: 4 });
        });
      }
    }

    // focal points of lenses / mirrors (engine paraxial trace at the beam's wavelength)
    if (p.result && prefs.focal !== "off") {
      for (const q of p.result.paraxial ?? []) {
        const sel = q.id === p.selected || q.id === hover?.id;
        if (prefs.focal === "selected" && !sel) continue;
        const e = p.elements.find((x) => x.id === q.id);
        if (!e) continue;
        const [ex, ey] = toScreen(e.position[0], e.position[1]);
        const same = q.efl_mm[0] != null && q.efl_mm[1] != null && Math.abs(q.efl_mm[0]! - q.efl_mm[1]!) < 1e-6 * Math.abs(q.efl_mm[0]!);
        for (let k = 0; k < 2; k++) {
          if (same && k === 1) continue;
          const f = q.efl_mm[k];
          if (f == null) continue;
          const ax = same ? "" : k === 0 ? "ₓ" : "ᵧ";
          for (const [pt, back] of [[q.back_focus[k], true], [q.front_focus[k], false]] as const) {
            if (!pt) continue;
            const [fx, fy] = toScreen(pt[0], pt[1]);
            const virtual = back ? (q.bfl_mm[k] ?? 0) < 0 : (q.ffl_mm[k] ?? 0) < 0;
            if (sel) {
              g.strokeStyle = T.focalLine;
              g.setLineDash([2, 4]);
              g.beginPath(); g.moveTo(ex, ey); g.lineTo(fx, fy); g.stroke();
              g.setLineDash([]);
            }
            g.strokeStyle = FOCAL;
            g.fillStyle = FOCAL;
            g.lineWidth = 1.5;
            g.beginPath();
            g.moveTo(fx, fy - 5); g.lineTo(fx + 5, fy); g.lineTo(fx, fy + 5); g.lineTo(fx - 5, fy); g.closePath();
            if (back && !virtual) g.fill(); else g.stroke();
            g.lineWidth = 1;
            if (sel) {
              const name = back ? `F′${ax}` : `F${ax}`;
              const txt = back ? `${name} f = ${fmt(f, 4)} mm${virtual ? " (virtual)" : ""} · BFL ${fmt(q.bfl_mm[k]!, 4)}` : `${name} FFL ${fmt(q.ffl_mm[k]!, 4)} mm`;
              labels.push({ ax: fx, ay: fy, text: txt, color: FOCAL, prio: 3, r: 6 });
            }
          }
        }
      }
    }

    // power badges on detectors and absorbers (beam dumps, apertures, tubes)
    if (p.result && prefs.powers) {
      for (const d of p.result.detectors) {
        const e = p.elements.find((x) => x.id === d.id);
        if (!e || d.power_w <= 0) continue;
        const [sx, sy] = toScreen(e.position[0], e.position[1]);
        labels.push({ ax: sx, ay: sy, text: `▣ ${fmtPower(d.power_w)}`, color: T.power, prio: 2, bold: true, r: 8 });
      }
      for (const a of p.result.elements) {
        const e = p.elements.find((x) => x.id === a.id);
        if (!e || !["beam_dump", "aperture", "beam_tube"].includes(e.kind) || a.absorbed_w < 1e-12) continue;
        const [sx, sy] = toScreen(e.position[0], e.position[1]);
        labels.push({ ax: sx, ay: sy, text: `↓ ${fmtPower(a.absorbed_w)}`, color: T.absorbed, prio: 1, r: 8 });
      }
    }

    // safety markers: main-beam breakdown hot spots, flagged ghost foci
    if (p.result && prefs.safety) {
      for (const cst of p.result.caustics) {
        const bd = cst.breakdown;
        if (!bd || bd.level === "ok") continue;
        const [hx, hy] = toScreen(bd.max_at_pos[0], bd.max_at_pos[1]);
        const col = bd.level === "likely" ? "#f85149" : "#d29922";
        g.strokeStyle = col;
        g.lineWidth = 2;
        g.beginPath(); g.arc(hx, hy, 12, 0, 2 * Math.PI); g.stroke();
        g.lineWidth = 1;
        labels.push({ ax: hx, ay: hy, text: `⚡ ${bd.level === "likely" ? "air breakdown" : "ionisation risk"} ${bd.max_intensity_w_cm2.toExponential(1)} W/cm²`, color: col, prio: 5, bold: true, r: 13 });
      }
      const ghosts = p.result.safety?.ghosts?.foci.filter((f) => ["caution", "likely", "damage likely"].includes(f.level)) ?? [];
      for (const f of ghosts.slice(0, 12)) {
        const col = f.level === "caution" ? "#d29922" : "#f85149";
        if (f.path_points.length > 1) {
          g.strokeStyle = col;
          g.globalAlpha = 0.6;
          g.setLineDash([5, 4]);
          g.beginPath();
          f.path_points.forEach((q, i) => { const [x, y] = toScreen(q[0], q[1]); if (i) g.lineTo(x, y); else g.moveTo(x, y); });
          g.stroke();
          g.setLineDash([]);
          g.globalAlpha = 1;
        }
        const [hx, hy] = toScreen(f.pos[0], f.pos[1]);
        g.strokeStyle = col;
        g.lineWidth = 2;
        g.beginPath(); g.arc(hx, hy, 10, 0, 2 * Math.PI); g.stroke();
        g.lineWidth = 1;
        const what = f.element_id ? (f.main_beam ? "bulk damage" : "ghost: bulk damage") : (f.level === "likely" ? "ghost: air breakdown" : "ghost: ionisation risk");
        labels.push({ ax: hx, ay: hy, text: `${f.element_id ? "🔥" : "⚡"} ${what} ${f.intensity_w_cm2.toExponential(1)} W/cm²`, color: col, prio: 4, bold: true, r: 11 });
      }
    }

    // snapping highlight
    if (snapHint) {
      const [a, b] = snapHint;
      const [sa, sb] = [toScreen(a[0], a[1]), toScreen(b[0], b[1])];
      g.strokeStyle = "rgba(88,166,255,0.9)";
      g.lineWidth = 3;
      g.beginPath(); g.moveTo(sa[0], sa[1]); g.lineTo(sb[0], sb[1]); g.stroke();
      g.lineWidth = 1;
    }

    // elements
    for (const e of p.elements) {
      const r = rotation(e);
      const sel = e.id === p.selected;
      const bad = e.id === p.errorId;
      g.globalAlpha = e.enabled ? 1 : 0.35;
      for (const poly of outline(e)) {
        const pts = poly.pts.map(([x, z]) => {
          const w = toWorld(e, [x, 0, z], r);
          return toScreen(w[0], w[1]);
        });
        const [fill, stroke] = (T.additive ? ROLE_STYLE : ROLE_LIGHT)[poly.role];
        g.beginPath();
        pts.forEach(([x, y], i) => (i ? g.lineTo(x, y) : g.moveTo(x, y)));
        if (poly.closed) g.closePath();
        if (poly.closed && fill) { g.fillStyle = fill; g.fill(); }
        g.strokeStyle = bad ? "#f85149" : sel ? T.fg : stroke;
        g.lineWidth = bad ? 3 : poly.role === "coat" ? 2.5 : sel ? 2 : 1.2;
        g.stroke();
      }
      const a0 = toWorld(e, [0, 0, 0], r), a1 = toWorld(e, [0, 0, 10], r);
      const [sx0, sy0] = toScreen(a0[0], a0[1]), [sx1, sy1] = toScreen(a1[0], a1[1]);
      g.strokeStyle = sel ? T.arrowSel : T.arrow;
      g.lineWidth = 1;
      g.setLineDash([3, 3]);
      g.beginPath(); g.moveTo(sx0, sy0); g.lineTo(sx1, sy1); g.stroke();
      g.setLineDash([]);
      if (prefs.labels || sel || bad) labels.push({ ax: sx0, ay: sy0, text: e.name, color: bad ? "#f85149" : sel ? T.fg : T.label, prio: sel || bad ? 6 : 1, bold: sel, r: 7 });
      if (sel) {
        const [hx, hy] = rotHandle(e);
        const [shx, shy] = toScreen(hx, hy);
        g.strokeStyle = T.arrow;
        g.beginPath(); g.moveTo(sx0, sy0); g.lineTo(shx, shy); g.stroke();
        g.fillStyle = "#58a6ff";
        g.beginPath(); g.arc(shx, shy, 6, 0, 2 * Math.PI); g.fill();
      }
      g.globalAlpha = 1;
    }

    // measuring tool
    if (p.measure) {
      const pts = [...mpts];
      if (pts.length === 1 && cursor) pts.push(snapPoint(cursor[0], cursor[1]));
      g.strokeStyle = "#58a6ff";
      g.fillStyle = "#58a6ff";
      for (const q of pts) { const [sx, sy] = toScreen(q[0], q[1]); g.beginPath(); g.arc(sx, sy, 4, 0, 2 * Math.PI); g.fill(); }
      if (pts.length === 2) {
        const [a, b] = pts;
        const [sa, sb] = [toScreen(a[0], a[1]), toScreen(b[0], b[1])];
        g.lineWidth = 1.5;
        g.setLineDash([6, 3]);
        g.beginPath(); g.moveTo(sa[0], sa[1]); g.lineTo(sb[0], sb[1]); g.stroke();
        g.setLineDash([]);
        g.lineWidth = 1;
        const dx = b[0] - a[0], dy = b[1] - a[1];
        labels.push({ ax: (sa[0] + sb[0]) / 2, ay: (sa[1] + sb[1]) / 2, text: `${fmt(Math.hypot(dx, dy), 5)} mm · ${fmt((Math.atan2(dy, dx) * 180) / Math.PI, 4)}°  (Δx ${fmt(dx, 4)}, Δy ${fmt(dy, 4)})`, color: "#58a6ff", prio: 7, bold: true, r: 4 });
      }
    }

    // labels: highest priority first, at the nearest free spot around the anchor (leader line
    // when pushed outward); low-priority labels that do not fit are dropped
    const placed: [number, number, number, number][] = [];
    const free = (x: number, y: number, w: number, h: number) => x >= 2 && y >= 2 && x + w <= size[0] - 2 && y + h <= size[1] - 2 && !placed.some(([a, b, c, d]) => x < c + 2 && x + w > a - 2 && y < d + 2 && y + h > b - 2);
    labels.sort((a, b) => b.prio - a.prio);
    const dirs: P2[] = [[1, 1], [1, -1], [-1, 1], [-1, -1], [1, 0], [-1, 0], [0, 1], [0, -1]];
    for (const l of labels) {
      g.font = `${l.bold ? "600 " : ""}${l.prio >= 3 ? 12 : 11}px system-ui, sans-serif`;
      const w = g.measureText(l.text).width + 6, h = 15;
      let spot: P2 | null = null;
      let ring = 0;
      for (const [ri, rr] of [(l.r ?? 4) + 4, (l.r ?? 4) + 24, (l.r ?? 4) + 48, (l.r ?? 4) + 80, (l.r ?? 4) + 120].entries()) {
        for (const [dx, dy] of dirs) {
          const x = dx > 0 ? l.ax + rr : dx < 0 ? l.ax - rr - w : l.ax - w / 2;
          const y = dy > 0 ? l.ay + rr * 0.6 : dy < 0 ? l.ay - rr * 0.6 - h : l.ay - h / 2;
          if (free(x, y, w, h)) { spot = [x, y]; ring = ri; break; }
        }
        if (spot) break;
      }
      if (!spot) {
        if (l.prio < 3) continue;
        // important labels: stack below/above the anchor until a free row is found
        for (let k = 1; k < 30 && !spot; k++) {
          for (const sgn of [1, -1]) {
            const y = l.ay + sgn * (12 + k * 16) - (sgn < 0 ? h : 0);
            if (free(l.ax + 8, y, w, h)) { spot = [l.ax + 8, y]; ring = 1; break; }
          }
        }
        spot ??= [l.ax + 8, l.ay + 8];
      }
      placed.push([spot[0], spot[1], spot[0] + w, spot[1] + h]);
      if (ring > 0) {
        g.strokeStyle = l.color;
        g.globalAlpha = 0.5;
        g.beginPath(); g.moveTo(l.ax, l.ay); g.lineTo(Math.max(spot[0], Math.min(l.ax, spot[0] + w)), Math.max(spot[1], Math.min(l.ay, spot[1] + h))); g.stroke();
        g.globalAlpha = 1;
      }
      if (l.prio >= 2) {
        g.fillStyle = T.labelBg;
        g.fillRect(spot[0], spot[1], w, h);
      }
      g.fillStyle = l.color;
      g.fillText(l.text, spot[0] + 3, spot[1] + 11.5);
    }

    // scale bar, cursor
    const nice = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000];
    const len = nice.find((n) => n * view.scale > 80) ?? 1000;
    g.strokeStyle = T.text;
    g.fillStyle = T.text;
    g.lineWidth = 2;
    g.beginPath(); g.moveTo(16, size[1] - 20); g.lineTo(16 + len * view.scale, size[1] - 20); g.stroke();
    g.lineWidth = 1;
    g.font = "11px system-ui, sans-serif";
    g.fillText(`${len} mm`, 16, size[1] - 26);
    if (cursor) g.fillText(`x ${cursor[0].toFixed(1)}  y ${cursor[1].toFixed(1)} mm`, size[0] - 150, size[1] - 14);
    if (prefs.envelope && p.result?.caustics.length) g.fillText(`beam envelope ×${prefs.envMag}`, size[0] - 150, size[1] - 30);
    if (p.measure) g.fillText("measuring: click two points (snaps to elements, focal points, waists) · Esc ends", 16, 18);
  });

  const snapV = (v: number, step: number) => (p.prefs.snap ? Math.round(v / step) * step : Math.round(v * 100) / 100);

  const onDown = (ev: React.PointerEvent) => {
    const rect = canvasRef.current!.getBoundingClientRect();
    const sx = ev.clientX - rect.left, sy = ev.clientY - rect.top;
    const [wx, wy] = toWorldXY(sx, sy);
    (ev.target as Element & HTMLElement).setPointerCapture?.(ev.pointerId);
    if (p.measure && ev.button === 0) {
      const q = snapPoint(wx, wy);
      setMpts((m) => (m.length >= 2 ? [q] : [...m, q]));
      return;
    }
    const sel = p.elements.find((e) => e.id === p.selected);
    if (sel) {
      const [hx, hy] = rotHandle(sel);
      const [shx, shy] = toScreen(hx, hy);
      if (Math.hypot(shx - sx, shy - sy) < 10) {
        drag.current = { mode: "rotate", id: sel.id, sx, sy, v0: view };
        return;
      }
    }
    const cands = ev.button === 0 ? hitAll(wx, wy) : [];
    if (cands.length) {
      // keep the current selection if it is under the cursor (so it can be dragged); a click
      // without moving then cycles to the next element underneath
      const wasSel = !!p.selected && cands.some((c) => c.id === p.selected);
      const hit = wasSel ? cands.find((c) => c.id === p.selected)! : cands[0];
      p.onSelect(hit.id);
      drag.current = { mode: "move", id: hit.id, sx, sy, v0: view, pos0: [...hit.position], grab: [wx - hit.position[0], wy - hit.position[1]], cands: cands.map((c) => c.id), wasSel };
    } else {
      // deselect only on a click on empty table (pointer up without moving), not when panning
      drag.current = { mode: "pan", sx, sy, v0: view, button: ev.button };
    }
  };
  const onMove = (ev: React.PointerEvent) => {
    const rect = canvasRef.current!.getBoundingClientRect();
    const sx = ev.clientX - rect.left, sy = ev.clientY - rect.top;
    const [wx, wy] = toWorldXY(sx, sy);
    setCursor([wx, wy]);
    const d = drag.current;
    if (!d) {
      const h = p.measure ? undefined : hitAll(wx, wy)[0];
      setHover(h ? { id: h.id, sx, sy } : null);
      return;
    }
    setHover(null);
    if (!d.moved && Math.hypot(sx - d.sx, sy - d.sy) < 3) return; // click jitter
    d.moved = true;
    if (d.mode === "pan") {
      userMoved.current = true;
      setView({ ...d.v0, cx: d.v0.cx - (sx - d.sx) / d.v0.scale, cy: d.v0.cy + (sy - d.sy) / d.v0.scale });
    } else if (d.mode === "move" && d.id && d.pos0 && d.grab) {
      const e = p.elements.find((q) => q.id === d.id)!;
      const tx = wx - d.grab[0], ty = wy - d.grab[1];
      // snap onto a main beam (Alt: free placement)
      if (p.prefs.beamSnap && !ev.altKey) {
        let best: { q: P2; seg: [P2, P2]; dist: number } | null = null;
        for (const seg of beamSegments()) {
          const [a, b] = seg;
          const vx = b[0] - a[0], vy = b[1] - a[1];
          const t = Math.max(0, Math.min(1, ((tx - a[0]) * vx + (ty - a[1]) * vy) / (vx * vx + vy * vy)));
          const q: P2 = [a[0] + t * vx, a[1] + t * vy];
          const dist = Math.hypot(q[0] - tx, q[1] - ty) * view.scale;
          if (dist < 12 && (!best || dist < best.dist)) best = { q, seg, dist };
        }
        if (best) {
          const [a, b] = best.seg;
          // keep grid steps along the beam: project the grid-snapped point onto the beam line
          const step = ev.shiftKey ? 1 : 12.5;
          const gx = snapV(tx, step), gy = snapV(ty, step);
          const vx = b[0] - a[0], vy = b[1] - a[1];
          const t = Math.max(0, Math.min(1, ((gx - a[0]) * vx + (gy - a[1]) * vy) / (vx * vx + vy * vy)));
          const q: P2 = [a[0] + t * vx, a[1] + t * vy];
          const patch: Partial<Element> = { position: [Math.round(q[0] * 1000) / 1000, Math.round(q[1] * 1000) / 1000, d.pos0[2]] };
          if (INLINE.has(e.kind)) patch.yaw = Math.round(((Math.atan2(b[1] - a[1], b[0] - a[0]) * 180) / Math.PI) * 1000) / 1000;
          setSnapHint(best.seg);
          p.onChange(d.id, patch, false);
          return;
        }
      }
      setSnapHint(null);
      const step = ev.shiftKey ? 1 : 12.5;
      p.onChange(d.id, { position: [snapV(tx, step), snapV(ty, step), d.pos0[2]] } as Partial<Element>, false);
    } else if (d.mode === "rotate" && d.id) {
      const e = p.elements.find((q) => q.id === d.id)!;
      let yaw = (Math.atan2(wy - e.position[1], wx - e.position[0]) * 180) / Math.PI;
      if (p.prefs.snap && !ev.shiftKey) yaw = Math.round(yaw / 7.5) * 7.5;
      p.onChange(d.id, { yaw: Math.round(yaw * 1000) / 1000 } as Partial<Element>, false);
    }
  };
  const onUp = () => {
    const d = drag.current;
    setSnapHint(null);
    // commit (undo step + full run) only if the element was actually moved or rotated
    if (d && d.id && d.mode !== "pan" && d.moved) p.onChange(d.id, {}, true);
    // a click (no movement) on an element that was already selected cycles to the next one below
    if (d && d.mode === "move" && !d.moved && d.wasSel && d.cands && d.cands.length > 1) {
      const i = d.cands.indexOf(d.id!);
      p.onSelect(d.cands[(i + 1) % d.cands.length]);
    }
    if (d && d.mode === "pan" && !d.moved && d.button === 0) p.onSelect(null);
    drag.current = null;
  };
  const onWheel = (ev: React.WheelEvent) => {
    const rect = canvasRef.current!.getBoundingClientRect();
    const sx = ev.clientX - rect.left, sy = ev.clientY - rect.top;
    const [wx, wy] = toWorldXY(sx, sy);
    userMoved.current = true;
    const f = Math.exp(-ev.deltaY * 0.0015);
    const scale = Math.min(2000, Math.max(0.05, view.scale * f));
    setView({ scale, cx: wx - (sx - size[0] / 2) / scale, cy: wy + (sy - size[1] / 2) / scale });
  };

  const he = hover ? p.elements.find((e) => e.id === hover.id) : null;
  return (
    <>
      <canvas
        ref={canvasRef}
        onPointerDown={onDown}
        onPointerMove={onMove}
        onPointerUp={onUp}
        onPointerLeave={() => { setCursor(null); setHover(null); }}
        onWheel={onWheel}
        onDragOver={(e) => e.preventDefault()}
        onDrop={(e) => {
          e.preventDefault();
          const rect = canvasRef.current!.getBoundingClientRect();
          const [wx, wy] = toWorldXY(e.clientX - rect.left, e.clientY - rect.top);
          p.dropPreset(snapV(wx, 12.5), snapV(wy, 12.5));
        }}
        onContextMenu={(e) => e.preventDefault()}
        style={{ display: "block", cursor: p.measure ? "crosshair" : drag.current?.mode === "pan" ? "grabbing" : hover ? "pointer" : "default", touchAction: "none" }}
      />
      {he && hover && <HoverCard e={he} result={p.result} x={hover.sx} y={hover.sy} w={size[0]} />}
    </>
  );
}

/** Element summary shown while hovering on the table. */
function HoverCard({ e, result, x, y, w }: { e: Element; result: SimResult | null; x: number; y: number; w: number }) {
  const rows: [string, string][] = [];
  const q = result?.paraxial?.find((r) => r.id === e.id);
  if (q) {
    const f = q.efl_mm;
    if (f[0] != null && f[1] != null && Math.abs(f[0] - f[1]) < 1e-6 * Math.abs(f[0])) rows.push(["focal length", `${fmt(f[0], 5)} mm @ ${fmt(q.wavelength_nm, 4)} nm`]);
    else rows.push(["focal length", `${f[0] != null ? fmt(f[0], 5) : "∞"} (x) / ${f[1] != null ? fmt(f[1], 5) : "∞"} (y) mm`]);
    const b = q.bfl_mm.find((v) => v != null);
    if (b != null) rows.push(["back focal length", `${fmt(b, 5)} mm`]);
  }
  if (e.kind === "mirror" && Math.abs(e.radius_mm) < 1e12) rows.push(["radius", `${fmt(e.radius_mm, 5)} mm`]);
  for (const c of result?.caustics ?? []) {
    const sb = c.surfaces.find((s) => s.element_id === e.id);
    if (sb) rows.push([`beam (${fmt(c.wavelength_nm, 4)} nm)`, `w = ${fmt(sb.wx, 3)} × ${fmt(sb.wy, 3)} mm${sb.power_in != null ? ` · ${fmt(100 * sb.power_in, 3)} % of the source` : ""}`]);
  }
  const det = result?.detectors.find((d) => d.id === e.id);
  if (det) rows.push(["detected", `${fmtPower(det.power_w)} · w₂σ ${fmt(det.w_2sigma_mm[0], 3)} × ${fmt(det.w_2sigma_mm[1], 3)} mm`]);
  const ab = result?.elements.find((a) => a.id === e.id);
  if (ab && ab.absorbed_w > 0) rows.push(["absorbed", fmtPower(ab.absorbed_w)]);
  const th = result?.thermal.find((t) => t.id === e.id);
  if (th) rows.push(["steady state", `${fmt(th.steady_state_c, 4)} °C`]);
  const dmg = [...(result?.safety?.damage ?? []), ...(result?.safety?.ghosts?.damage ?? [])].filter((d) => d.element_id === e.id);
  if (dmg.length) rows.push(["LIDT use", `${fmt(100 * Math.max(...dmg.map((d) => d.ratio)), 3)} % (worst surface)`]);
  const warns = (result?.warnings ?? []).filter((t) => e.name && t.includes(e.name)).length;
  if (warns) rows.push(["warnings", `${warns} (see Log)`]);
  const left = x + 16 + 300 > w ? x - 316 : x + 16;
  return (
    <div className="hover-card" style={{ left, top: y + 12 }}>
      <b>{e.name}</b> <span className="muted">{KIND_LABEL[e.kind] ?? e.kind}</span>
      {rows.length > 0 && <table><tbody>{rows.map(([k, v]) => <tr key={k}><td className="muted">{k}</td><td>{v}</td></tr>)}</tbody></table>}
      {!result && <div className="muted small">Run the simulation for beam data.</div>}
    </div>
  );
}

export { toLocal, fmt };
