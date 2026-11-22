// 2D optical-table top view: pan/zoom, drag to move, handle to rotate, rays + caustic overlay.
import { useEffect, useRef, useState } from "react";
import type { Element, SimResult } from "./types";
import { outline, rotation, toWorld, toLocal, wavelengthRGB, fmt } from "./geom";

interface Props {
  elements: Element[];
  result: SimResult | null;
  selected: string | null;
  onSelect: (id: string | null) => void;
  onChange: (id: string, patch: Partial<Element>, commit: boolean) => void;
  snap: boolean;
  showRays: boolean;
  showCaustic: boolean;
  causticMag: number;
  showGhosts: boolean;
  dropPreset: (x: number, y: number) => void;
  /** Changing this number zooms the view to fit all elements. */
  fitKey?: number;
}

type View = { cx: number; cy: number; scale: number }; // world mm at canvas centre, px per mm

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

export default function TableView(p: Props) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [view, setView] = useState<View>({ cx: 150, cy: 0, scale: 2.5 });
  const drag = useRef<null | { mode: "pan" | "move" | "rotate"; id?: string; sx: number; sy: number; v0: View; pos0?: [number, number, number]; yaw0?: number; grab?: [number, number] }>(null);
  const [cursor, setCursor] = useState<[number, number] | null>(null);
  const [size, setSize] = useState<[number, number]>([800, 600]);

  useEffect(() => {
    const el = canvasRef.current!.parentElement!;
    const ro = new ResizeObserver(() => setSize([el.clientWidth, el.clientHeight]));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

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

  const toScreen = (x: number, y: number, v = view): [number, number] => [size[0] / 2 + (x - v.cx) * v.scale, size[1] / 2 - (y - v.cy) * v.scale];
  const toWorldXY = (sx: number, sy: number, v = view): [number, number] => [v.cx + (sx - size[0] / 2) / v.scale, v.cy - (sy - size[1] / 2) / v.scale];

  // hit test: element whose outline contains the point (or near its origin)
  const hitTest = (wx: number, wy: number): Element | null => {
    let best: Element | null = null;
    let bestD = 8 / view.scale;
    for (const e of p.elements) {
      const r = rotation(e);
      for (const poly of outline(e)) {
        const pts = poly.pts.map(([x, z]) => toWorld(e, [x, 0, z], r));
        if (poly.closed && pts.length > 2) {
          let inside = false;
          for (let i = 0, j = pts.length - 1; i < pts.length; j = i++) {
            const [xi, yi] = pts[i], [xj, yj] = pts[j];
            if (yi > wy !== yj > wy && wx < ((xj - xi) * (wy - yi)) / (yj - yi) + xi) inside = !inside;
          }
          if (inside) return e;
        }
      }
      const d = Math.hypot(e.position[0] - wx, e.position[1] - wy);
      if (d < bestD) { bestD = d; best = e; }
    }
    return best;
  };

  const rotHandle = (e: Element): [number, number] => {
    const r = rotation(e);
    const reach = Math.max(18, ...outline(e).flatMap((q) => q.pts.map(([x, z]) => Math.hypot(x, z)))) + 10 / view.scale;
    const w = toWorld(e, [0, 0, reach], r);
    return [w[0], w[1]];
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
    g.fillStyle = "#0d1117";
    g.fillRect(0, 0, size[0], size[1]);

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
    drawGrid(1, "rgba(255,255,255,0.03)");
    drawGrid(5, "rgba(255,255,255,0.05)");
    drawGrid(25, "rgba(255,255,255,0.18)", true);
    // axes
    g.strokeStyle = "rgba(255,255,255,0.15)";
    g.beginPath();
    const [ax, ay] = toScreen(0, 0);
    g.moveTo(ax, 0); g.lineTo(ax, size[1]); g.moveTo(0, ay); g.lineTo(size[0], ay);
    g.stroke();

    // rays
    if (p.result && p.showRays) {
      g.globalCompositeOperation = "lighter";
      g.lineWidth = 1;
      for (const s of p.result.segments) {
        if (!p.showGhosts && s[9] > 0) continue;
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
    if (p.result && p.showCaustic) {
      for (const cst of p.result.caustics) {
        const sm = cst.samples;
        if (sm.length < 2) continue;
        const left: [number, number][] = [], right: [number, number][] = [];
        for (let i = 0; i < sm.length; i++) {
          const a = sm[Math.max(0, i - 1)].pos, b = sm[Math.min(sm.length - 1, i + 1)].pos;
          let dx = b[0] - a[0], dy = b[1] - a[1];
          const l = Math.hypot(dx, dy) || 1;
          dx /= l; dy /= l;
          const w = sm[i].wx * p.causticMag;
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
        const bd = cst.breakdown;
        if (bd && bd.level !== "ok") {
          const [hx, hy] = toScreen(bd.max_at_pos[0], bd.max_at_pos[1]);
          const col = bd.level === "likely" ? "#f85149" : "#d29922";
          g.strokeStyle = col;
          g.lineWidth = 2;
          g.beginPath();
          g.arc(hx, hy, 12, 0, 2 * Math.PI);
          g.stroke();
          g.fillStyle = col;
          g.font = "bold 13px system-ui, sans-serif";
          g.fillText(`⚡ ${bd.level === "likely" ? "air breakdown" : "ionisation risk"} ${bd.max_intensity_w_cm2.toExponential(1)} W/cm²`, hx + 15, hy - 10);
          g.lineWidth = 1;
        }
        for (const w of cst.waists) {
          const [sx, sy] = toScreen(w.pos[0], w.pos[1]);
          g.fillStyle = "#ff6b6b";
          g.beginPath();
          g.arc(sx, sy, 3, 0, 2 * Math.PI);
          g.fill();
        }
      }
    }

    // elements; labels that would overlap an already drawn one are skipped (dense tables)
    const placed: [number, number, number, number][] = [];
    const free = (x: number, y: number, w: number) => !placed.some(([a, b, c, d]) => x < c && x + w > a && y - 11 < d && y + 3 > b);
    for (const e of p.elements) {
      const r = rotation(e);
      const sel = e.id === p.selected;
      g.globalAlpha = e.enabled ? 1 : 0.35;
      for (const poly of outline(e)) {
        const pts = poly.pts.map(([x, z]) => {
          const w = toWorld(e, [x, 0, z], r);
          return toScreen(w[0], w[1]);
        });
        const [fill, stroke] = ROLE_STYLE[poly.role];
        g.beginPath();
        pts.forEach(([x, y], i) => (i ? g.lineTo(x, y) : g.moveTo(x, y)));
        if (poly.closed) g.closePath();
        if (poly.closed && fill) { g.fillStyle = fill; g.fill(); }
        g.strokeStyle = sel ? "#ffffff" : stroke;
        g.lineWidth = poly.role === "coat" ? 2.5 : sel ? 2 : 1.2;
        g.stroke();
      }
      // optical-axis arrow (direction light should travel through / toward the front)
      const a0 = toWorld(e, [0, 0, 0], r), a1 = toWorld(e, [0, 0, 10], r);
      const [sx0, sy0] = toScreen(a0[0], a0[1]), [sx1, sy1] = toScreen(a1[0], a1[1]);
      g.strokeStyle = sel ? "rgba(255,255,255,0.8)" : "rgba(255,255,255,0.25)";
      g.lineWidth = 1;
      g.setLineDash([3, 3]);
      g.beginPath(); g.moveTo(sx0, sy0); g.lineTo(sx1, sy1); g.stroke();
      g.setLineDash([]);
      g.fillStyle = sel ? "#fff" : "rgba(220,220,220,0.75)";
      g.font = "11px system-ui, sans-serif";
      const lab = toWorld(e, [0, 0, 0], r);
      const [lx, ly] = toScreen(lab[0], lab[1]);
      const tw = g.measureText(e.name).width;
      const spot = [[lx + 8, ly + 18], [lx + 8, ly - 8], [lx - tw - 8, ly + 18], [lx - tw - 8, ly - 8]].find(([x, y]) => free(x, y, tw)) ?? (sel ? [lx + 8, ly + 18] : null);
      if (spot) {
        g.fillText(e.name, spot[0], spot[1]);
        placed.push([spot[0], spot[1] - 11, spot[0] + tw, spot[1] + 3]);
      }
      if (sel) {
        const [hx, hy] = rotHandle(e);
        const [shx, shy] = toScreen(hx, hy);
        g.strokeStyle = "rgba(255,255,255,0.5)";
        g.beginPath(); g.moveTo(sx0, sy0); g.lineTo(shx, shy); g.stroke();
        g.fillStyle = "#58a6ff";
        g.beginPath(); g.arc(shx, shy, 6, 0, 2 * Math.PI); g.fill();
      }
      g.globalAlpha = 1;
    }

    // scale bar
    const nice = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000];
    const len = nice.find((n) => n * view.scale > 80) ?? 1000;
    g.strokeStyle = "#ccc";
    g.fillStyle = "#ccc";
    g.lineWidth = 2;
    g.beginPath(); g.moveTo(16, size[1] - 20); g.lineTo(16 + len * view.scale, size[1] - 20); g.stroke();
    g.font = "11px system-ui, sans-serif";
    g.fillText(`${len} mm`, 16, size[1] - 26);
    if (cursor) g.fillText(`x ${cursor[0].toFixed(1)}  y ${cursor[1].toFixed(1)} mm`, size[0] - 150, size[1] - 14);
    if (p.showCaustic && p.result?.caustics.length) g.fillText(`beam envelope ×${p.causticMag}`, size[0] - 150, size[1] - 30);
  });

  const snapV = (v: number, step: number) => (p.snap ? Math.round(v / step) * step : Math.round(v * 100) / 100);

  const onDown = (ev: React.PointerEvent) => {
    const rect = canvasRef.current!.getBoundingClientRect();
    const sx = ev.clientX - rect.left, sy = ev.clientY - rect.top;
    const [wx, wy] = toWorldXY(sx, sy);
    (ev.target as Element & HTMLElement).setPointerCapture?.(ev.pointerId);
    const sel = p.elements.find((e) => e.id === p.selected);
    if (sel) {
      const [hx, hy] = rotHandle(sel);
      const [shx, shy] = toScreen(hx, hy);
      if (Math.hypot(shx - sx, shy - sy) < 10) {
        drag.current = { mode: "rotate", id: sel.id, sx, sy, v0: view, yaw0: sel.yaw };
        return;
      }
    }
    const hit = ev.button === 0 ? hitTest(wx, wy) : null;
    if (hit) {
      p.onSelect(hit.id);
      drag.current = { mode: "move", id: hit.id, sx, sy, v0: view, pos0: [...hit.position], grab: [wx - hit.position[0], wy - hit.position[1]] };
    } else {
      if (ev.button === 0) p.onSelect(null);
      drag.current = { mode: "pan", sx, sy, v0: view };
      userMoved.current = true;
    }
  };
  const onMove = (ev: React.PointerEvent) => {
    const rect = canvasRef.current!.getBoundingClientRect();
    const sx = ev.clientX - rect.left, sy = ev.clientY - rect.top;
    const [wx, wy] = toWorldXY(sx, sy);
    setCursor([wx, wy]);
    const d = drag.current;
    if (!d) return;
    if (d.mode === "pan") {
      setView({ ...d.v0, cx: d.v0.cx - (sx - d.sx) / d.v0.scale, cy: d.v0.cy + (sy - d.sy) / d.v0.scale });
    } else if (d.mode === "move" && d.id && d.pos0 && d.grab) {
      const step = ev.shiftKey ? 1 : 12.5;
      p.onChange(d.id, { position: [snapV(wx - d.grab[0], step), snapV(wy - d.grab[1], step), d.pos0[2]] } as Partial<Element>, false);
    } else if (d.mode === "rotate" && d.id) {
      const e = p.elements.find((q) => q.id === d.id)!;
      let yaw = (Math.atan2(wy - e.position[1], wx - e.position[0]) * 180) / Math.PI;
      if (p.snap && !ev.shiftKey) yaw = Math.round(yaw / 7.5) * 7.5;
      p.onChange(d.id, { yaw: Math.round(yaw * 1000) / 1000 } as Partial<Element>, false);
    }
  };
  const onUp = () => {
    const d = drag.current;
    if (d && d.id && d.mode !== "pan") p.onChange(d.id, {}, true);
    drag.current = null;
  };
  const onWheel = (ev: React.WheelEvent) => {
    const rect = canvasRef.current!.getBoundingClientRect();
    const sx = ev.clientX - rect.left, sy = ev.clientY - rect.top;
    const [wx, wy] = toWorldXY(sx, sy);
    userMoved.current = true;
    const f = Math.exp(-ev.deltaY * 0.0015);
    const scale = Math.min(2000, Math.max(0.05, view.scale * f));
    // keep the point under the cursor fixed
    setView({ scale, cx: wx - (sx - size[0] / 2) / scale, cy: wy + (sy - size[1] / 2) / scale });
  };

  return (
    <canvas
      ref={canvasRef}
      onPointerDown={onDown}
      onPointerMove={onMove}
      onPointerUp={onUp}
      onPointerLeave={() => setCursor(null)}
      onWheel={onWheel}
      onDragOver={(e) => e.preventDefault()}
      onDrop={(e) => {
        e.preventDefault();
        const rect = canvasRef.current!.getBoundingClientRect();
        const [wx, wy] = toWorldXY(e.clientX - rect.left, e.clientY - rect.top);
        p.dropPreset(snapV(wx, 12.5), snapV(wy, 12.5));
      }}
      onContextMenu={(e) => e.preventDefault()}
      style={{ display: "block", cursor: drag.current?.mode === "pan" ? "grabbing" : "default", touchAction: "none" }}
      title={`Drag to move (Shift = 1 mm steps), blue handle to rotate, wheel to zoom, drag background to pan`}
    />
  );
}

export { toLocal, fmt };
