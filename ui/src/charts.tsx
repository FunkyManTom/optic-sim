// Minimal dependency-free charts: SVG line chart and canvas heatmap.
import { useEffect, useRef, useState } from "react";
import { fmt } from "./geom";

export interface Series { name: string; x: number[]; y: number[]; color: string; dashed?: boolean }

function ticks(lo: number, hi: number, n = 5): number[] {
  if (!(hi > lo)) return [lo];
  const step0 = (hi - lo) / n;
  const mag = Math.pow(10, Math.floor(Math.log10(step0)));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((s) => s >= step0) ?? step0;
  const out = [];
  for (let v = Math.ceil(lo / step) * step; v <= hi + 1e-9 * step; v += step) out.push(Math.abs(v) < step * 1e-9 ? 0 : v);
  return out;
}

export function LineChart({ series: series0, xLabel, yLabel, height = 180, yMin, yMax, markers = [], logY = false, hlines = [] }: { series: Series[]; xLabel: string; yLabel: string; height?: number; yMin?: number; yMax?: number; markers?: { x: number; label: string }[]; logY?: boolean; hlines?: { y: number; label: string; color: string }[] }) {
  const ref = useRef<HTMLDivElement>(null);
  const [w, setW] = useState(0);
  const [hover, setHover] = useState<number | null>(null);
  useEffect(() => {
    const ro = new ResizeObserver(() => setW(ref.current?.clientWidth ?? 0));
    ro.observe(ref.current!);
    return () => ro.disconnect();
  }, []);
  const tf = (v: number) => (logY ? (v > 0 ? Math.log10(v) : NaN) : v);
  const series = series0.map((s) => ({ ...s, y: s.y.map(tf) }));
  const all = series.filter((s) => s.x.length);
  if (!all.length) return <div ref={ref} className="muted">no data</div>;
  if (w <= 0) return <div ref={ref} style={{ width: "100%", height }} />;
  const xs = all.flatMap((s) => s.x), ys = [...all.flatMap((s) => s.y), ...hlines.map((h) => tf(h.y))].filter(isFinite);
  const x0 = Math.min(...xs), x1 = Math.max(...xs);
  let y0 = yMin !== undefined ? tf(yMin) : Math.min(...ys), y1 = yMax !== undefined ? tf(yMax) : Math.max(...ys);
  if (logY) { y0 = Math.floor(y0); y1 = Math.ceil(y1); }
  if (y1 - y0 < 1e-12 * Math.max(1, Math.abs(y1))) { y0 -= 0.5 * (Math.abs(y0) || 1); y1 += 0.5 * (Math.abs(y1) || 1); }
  const m = { l: 52, r: 10, t: 8, b: 32 };
  const pw = w - m.l - m.r, ph = height - m.t - m.b;
  const sx = (x: number) => m.l + ((x - x0) / (x1 - x0 || 1)) * pw;
  const sy = (y: number) => m.t + ph - ((y - y0) / (y1 - y0)) * ph;
  const hx = hover !== null ? x0 + ((hover - m.l) / pw) * (x1 - x0) : null;
  return (
    <div ref={ref} style={{ width: "100%", minWidth: 0, position: "relative", overflow: "hidden" }}>
      <svg width={w} height={height} style={{ display: "block" }} onMouseMove={(e) => { const r = (e.currentTarget as SVGElement).getBoundingClientRect(); const px = e.clientX - r.left; setHover(px >= m.l && px <= m.l + pw ? px : null); }} onMouseLeave={() => setHover(null)}>
        {(logY ? Array.from({ length: Math.round(y1 - y0) + 1 }, (_, i) => y0 + i).filter((_, i, a) => a.length < 9 || i % 2 === 0) : ticks(y0, y1)).map((t) => (
          <g key={`y${t}`}>
            <line x1={m.l} x2={m.l + pw} y1={sy(t)} y2={sy(t)} stroke="var(--grid)" />
            <text x={m.l - 6} y={sy(t) + 4} textAnchor="end" className="tick">{logY ? `1e${Math.round(t)}` : fmt(t, 3)}</text>
          </g>
        ))}
        {ticks(x0, x1, Math.max(2, Math.floor(pw / 80))).map((t) => (
          <g key={`x${t}`}>
            <line x1={sx(t)} x2={sx(t)} y1={m.t} y2={m.t + ph} stroke="var(--grid)" />
            <text x={sx(t)} y={m.t + ph + 14} textAnchor="middle" className="tick">{fmt(t, 4)}</text>
          </g>
        ))}
        {markers.map((mk, i) => (
          <g key={`m${i}`}>
            <line x1={sx(mk.x)} x2={sx(mk.x)} y1={m.t} y2={m.t + ph} stroke="var(--accent2)" strokeDasharray="3 3" />
            <text x={sx(mk.x) + 3} y={m.t + 10} className="tick" fill="var(--accent2)">{mk.label}</text>
          </g>
        ))}
        {hlines.map((h, i) => (
          <g key={`h${i}`}>
            <line x1={m.l} x2={m.l + pw} y1={sy(tf(h.y))} y2={sy(tf(h.y))} stroke={h.color} strokeDasharray="5 3" />
            <text x={m.l + pw - 4} y={sy(tf(h.y)) - 3} textAnchor="end" className="tick" fill={h.color}>{h.label}</text>
          </g>
        ))}
        {all.map((s) => (
          <polyline key={s.name} fill="none" stroke={s.color} strokeWidth={1.6} strokeDasharray={s.dashed ? "4 3" : undefined}
            points={s.x.map((x, i) => [x, s.y[i]] as const).filter(([, y]) => isFinite(y)).map(([x, y]) => `${sx(x).toFixed(1)},${sy(Math.min(Math.max(y, y0 - (y1 - y0)), y1 + (y1 - y0))).toFixed(1)}`).join(" ")} />
        ))}
        <text x={m.l + pw / 2} y={height - 4} textAnchor="middle" className="axis">{xLabel}</text>
        <text x={12} y={m.t + ph / 2} textAnchor="middle" className="axis" transform={`rotate(-90 12 ${m.t + ph / 2})`}>{yLabel}</text>
        {hover !== null && <line x1={hover} x2={hover} y1={m.t} y2={m.t + ph} stroke="var(--fg-dim)" />}
      </svg>
      {hx !== null && (
        <div className="chart-tip" style={{ left: Math.min(hover! + 8, w - 170) }}>
          <div>{xLabel}: {fmt(hx, 5)}</div>
          {all.map((s) => {
            let i = 0;
            while (i < s.x.length - 1 && s.x[i + 1] < hx) i++;
            return <div key={s.name} style={{ color: s.color }}>{s.name}: {fmt(logY ? Math.pow(10, s.y[i]) : s.y[i], 4)}</div>;
          })}
        </div>
      )}
      {all.length > 1 && (
        <div className="legend">{all.map((s) => <span key={s.name}><i style={{ background: s.color }} />{s.name}</span>)}</div>
      )}
    </div>
  );
}

// perceptual-ish "inferno"-like ramp
function ramp(t: number): [number, number, number] {
  const stops: [number, number, number, number][] = [
    [0, 0, 0, 4], [0.15, 31, 12, 72], [0.3, 85, 15, 109], [0.45, 136, 34, 106], [0.6, 186, 54, 85], [0.75, 227, 89, 51], [0.88, 249, 140, 10], [1, 252, 255, 164],
  ];
  for (let i = 1; i < stops.length; i++) {
    if (t <= stops[i][0]) {
      const a = stops[i - 1], b = stops[i];
      const f = (t - a[0]) / (b[0] - a[0]);
      return [a[1] + f * (b[1] - a[1]), a[2] + f * (b[2] - a[2]), a[3] + f * (b[3] - a[3])];
    }
  }
  return [252, 255, 164];
}

export function Heatmap({ data, nx, ny, width_mm, height_mm, log, unit }: { data: number[]; nx: number; ny: number; width_mm: number; height_mm: number; log: boolean; unit: string }) {
  const ref = useRef<HTMLCanvasElement>(null);
  const [hover, setHover] = useState<{ x: number; y: number; v: number } | null>(null);
  const max = Math.max(...data, 1e-300);
  useEffect(() => {
    const c = ref.current!;
    c.width = nx;
    c.height = ny;
    const g = c.getContext("2d")!;
    const img = g.createImageData(nx, ny);
    const lmin = Math.log10(max) - 4;
    for (let j = 0; j < ny; j++) {
      for (let i = 0; i < nx; i++) {
        const v = data[j * nx + i];
        let t = log ? (v > 0 ? (Math.log10(v) - lmin) / 4 : 0) : v / max;
        t = Math.min(1, Math.max(0, t));
        const [r, gg, b] = ramp(t);
        const k = ((ny - 1 - j) * nx + i) * 4; // row 0 = bottom
        img.data[k] = r; img.data[k + 1] = gg; img.data[k + 2] = b; img.data[k + 3] = 255;
      }
    }
    g.putImageData(img, 0, 0);
  }, [data, nx, ny, log, max]);
  const aspect = height_mm / width_mm;
  return (
    <div style={{ position: "relative" }}>
      <canvas ref={ref} className="heatmap" style={{ width: "100%", aspectRatio: `${1 / aspect}`, imageRendering: "pixelated" }}
        onMouseMove={(e) => {
          const r = e.currentTarget.getBoundingClientRect();
          const fx = (e.clientX - r.left) / r.width, fy = 1 - (e.clientY - r.top) / r.height;
          const i = Math.min(nx - 1, Math.floor(fx * nx)), j = Math.min(ny - 1, Math.floor(fy * ny));
          setHover({ x: (fx - 0.5) * width_mm, y: (fy - 0.5) * height_mm, v: data[j * nx + i] });
        }}
        onMouseLeave={() => setHover(null)} />
      <div className="heat-axis"><span>{fmt(-width_mm / 2)} mm</span><span>x (view toward source)</span><span>{fmt(width_mm / 2)} mm</span></div>
      <div className="muted small">{hover ? `x ${fmt(hover.x, 4)} mm, y ${fmt(hover.y, 4)} mm: ${fmt(hover.v, 4)} ${unit}` : `peak ${fmt(max, 4)} ${unit}${log ? " (log, 4 decades)" : ""}`}</div>
    </div>
  );
}
