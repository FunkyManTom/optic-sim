// Design workflow: optimisation (Nelder–Mead on any numeric scene parameter) and tolerancing
// (sensitivities + Monte-Carlo yield). All evaluations run in the engine (/api/optimize, /api/tolerance).
import { useEffect, useRef, useState } from "react";
import type { DesignVariable, Element, Goal, OptimizeResult, Quantity, Scene, SimResult, Tolerance, ToleranceResult } from "./types";
import { fromJson, toJson } from "./api";
import { LineChart } from "./charts";
import { fmt } from "./geom";

const STORE = "optic-sim-design-v1";

interface DesignState { variables: DesignVariable[]; goals: Goal[]; tolerances: Tolerance[]; maxEvals: number; rays: number; trials: number }

function loadState(): DesignState {
  const d: DesignState = { variables: [], goals: [], tolerances: [], maxEvals: 150, rays: 5000, trials: 100 };
  try {
    const s = localStorage.getItem(STORE);
    if (s) return { ...d, ...JSON.parse(s) };
  } catch { /* ignore */ }
  return d;
}

// ---- JSON-pointer helpers (same @id convention as the engine) ----
function resolve(scene: Scene, path: string): (string | number)[] | null {
  const out: (string | number)[] = [];
  for (const seg of path.replace(/^\//, "").split("/")) {
    if (seg.startsWith("@")) {
      const i = scene.elements.findIndex((e) => e.id === seg.slice(1));
      if (i < 0) return null;
      out.push(i);
    } else out.push(/^\d+$/.test(seg) ? Number(seg) : seg);
  }
  return out;
}
export function getPath(scene: Scene, path: string): number | null {
  const segs = resolve(scene, path);
  if (!segs) return null;
  let v: unknown = scene;
  for (const s of segs) {
    if (v == null || typeof v !== "object") return null;
    v = (v as Record<string | number, unknown>)[s];
  }
  return typeof v === "number" ? v : null;
}
export function setPath(scene: Scene, path: string, x: number): Scene {
  const segs = resolve(scene, path);
  if (!segs) return scene;
  const next = structuredClone(scene) as unknown as Record<string | number, unknown>;
  let o = next;
  for (const s of segs.slice(0, -1)) o = o[s] as Record<string | number, unknown>;
  o[segs[segs.length - 1]] = x;
  return next as unknown as Scene;
}

const SKIP = new Set(["enabled", "nx", "ny", "grid", "rays", "max_order"]);
const AXES = ["x", "y", "z"];

/** Numeric parameters of an element that can be varied: [path, label, current]. */
function params(e: Element): [string, string, number][] {
  const out: [string, string, number][] = [];
  for (const [k, v] of Object.entries(e)) {
    if (SKIP.has(k)) continue;
    if (typeof v === "number" && isFinite(v)) out.push([`/elements/@${e.id}/${k}`, k, v]);
    else if (Array.isArray(v) && v.length <= 3 && v.every((x) => typeof x === "number")) v.forEach((x, i) => isFinite(x) && out.push([`/elements/@${e.id}/${k}/${i}`, k === "position" ? AXES[i] : `${k}[${i}]`, x]));
  }
  return out;
}

const isAngle = (p: string) => /(yaw|pitch|roll|_deg)(\/\d)?$/.test(p);
const isPos = (p: string) => /position\/\d$/.test(p);

function labelOf(scene: Scene, path: string): string {
  const m = path.match(/^\/elements\/@([^/]+)\/(.+)$/);
  if (!m) return path;
  const e = scene.elements.find((x) => x.id === m[1]);
  const f = m[2].replace(/^position\/(\d)$/, (_s, i) => AXES[Number(i)]).replace(/\/(\d)$/, "[$1]");
  return `${e?.name || m[1]} · ${f}`;
}

const QUANTITIES: [Quantity["quantity"], string, "detector" | "element"][] = [
  ["detector_fraction", "Power fraction on detector", "detector"],
  ["detector_radius", "Spot radius (2σ) on detector", "detector"],
  ["detector_centroid", "Centroid on detector", "detector"],
  ["beam_radius", "Beam radius after element", "element"],
  ["divergence", "Divergence after element (mrad)", "element"],
  ["waist_radius", "Waist radius after element", "element"],
  ["waist_distance", "Waist distance after element", "element"],
  ["absorbed_fraction", "Absorbed fraction in element", "element"],
  ["conversion_efficiency", "Conversion efficiency of crystal", "element"],
];
const MODES: [Goal["mode"], string][] = [["target", "= target"], ["at_most", "≤"], ["at_least", "≥"], ["minimize", "minimise"], ["maximize", "maximise"]];

function targetOf(g: Goal): string {
  return "detector" in g ? g.detector : g.element;
}
function makeGoal(q: Quantity["quantity"], id: string, prev?: Goal): Goal {
  const kind = QUANTITIES.find((x) => x[0] === q)![2];
  const base = { mode: prev?.mode ?? "minimize", value: prev?.value ?? 0, weight: prev?.weight ?? 1, scale: prev?.scale ?? null };
  if (q === "detector_fraction" && !prev) Object.assign(base, { mode: "at_least", value: 0.99, scale: 0.01 });
  return (kind === "detector" ? { quantity: q, detector: id, axis: 0, ...base } : { quantity: q, element: id, ...base }) as Goal;
}

async function post<T>(url: string, body: unknown, signal: AbortSignal): Promise<T> {
  const r = await fetch(url, { method: "POST", headers: { "Content-Type": "application/json" }, body: toJson(body), signal });
  const t = await r.text();
  if (!r.ok) throw new Error(t);
  return fromJson<T>(t);
}

export default function Design({ scene, result, selected, onApply }: { scene: Scene; result: SimResult | null; selected: Element | null; onApply: (s: Scene) => void }) {
  const [st, setSt] = useState<DesignState>(loadState);
  const [tab, setTab] = useState<"opt" | "tol">("opt");
  const [busy, setBusy] = useState<null | "opt" | "tol">(null);
  const [progress, setProgress] = useState(0);
  const [err, setErr] = useState("");
  const [opt, setOpt] = useState<OptimizeResult | null>(null);
  const [tol, setTol] = useState<ToleranceResult | null>(null);
  const [pick, setPick] = useState("");
  const ctl = useRef<AbortController | null>(null);
  useEffect(() => { try { localStorage.setItem(STORE, JSON.stringify(st)); } catch { /* ignore */ } }, [st]);
  const upd = (p: Partial<DesignState>) => setSt((s) => ({ ...s, ...p }));

  const dets = scene.elements.filter((e) => e.kind === "detector");
  const els = scene.elements.filter((e) => e.kind !== "detector");
  const ps = selected ? params(selected) : [];
  const pickPath = ps.find((p) => p[0] === pick)?.[0] ?? ps[0]?.[0] ?? "";
  const missing = (p: string) => getPath(scene, p) == null;

  const addVar = () => {
    const v = getPath(scene, pickPath);
    if (v == null || st.variables.some((x) => x.path === pickPath)) return;
    const d = isPos(pickPath) ? 10 : isAngle(pickPath) ? 5 : Math.max(Math.abs(v) * 0.2, 1);
    upd({ variables: [...st.variables, { path: pickPath, min: v - d, max: v + d }] });
  };
  const addTol = () => {
    const v = getPath(scene, pickPath);
    if (v == null || st.tolerances.some((x) => x.path === pickPath)) return;
    const d = isPos(pickPath) ? 0.1 : isAngle(pickPath) ? 0.1 : Math.max(Math.abs(v) * 0.01, 1e-3);
    upd({ tolerances: [...st.tolerances, { path: pickPath, delta: d, distribution: "uniform" }] });
  };
  const addGoal = () => {
    const g = dets.length ? makeGoal("detector_fraction", dets[0].id) : els.length ? makeGoal("beam_radius", els[0].id) : null;
    if (g) upd({ goals: [...st.goals, g] });
  };
  const setGoal = (i: number, g: Goal) => upd({ goals: st.goals.map((x, j) => (j === i ? g : x)) });

  const pollProgress = (signal: AbortSignal) => {
    let base = -1;
    const t = setInterval(async () => {
      if (signal.aborted) { clearInterval(t); return; }
      try {
        const r = await (await fetch("/api/design/progress")).json();
        if (base < 0) base = r.evaluations;
        setProgress(r.evaluations - base);
      } catch { /* ignore */ }
    }, 600);
    return () => clearInterval(t);
  };
  const runOpt = async () => {
    setErr(""); setOpt(null); setBusy("opt"); setProgress(0);
    const c = new AbortController(); ctl.current = c;
    const stopPoll = pollProgress(c.signal);
    try {
      setOpt(await post<OptimizeResult>("/api/optimize", { scene, variables: st.variables, goals: st.goals, max_evaluations: st.maxEvals, rays: st.rays }, c.signal));
    } catch (e) { if (!c.signal.aborted) setErr(String(e).replace(/^Error: /, "")); }
    finally { stopPoll(); setBusy(null); }
  };
  const runTol = async () => {
    setErr(""); setTol(null); setBusy("tol"); setProgress(0);
    const c = new AbortController(); ctl.current = c;
    const stopPoll = pollProgress(c.signal);
    try {
      setTol(await post<ToleranceResult>("/api/tolerance", { scene, tolerances: st.tolerances, goals: st.goals, trials: st.trials, rays: st.rays, seed: scene.settings.seed }, c.signal));
    } catch (e) { if (!c.signal.aborted) setErr(String(e).replace(/^Error: /, "")); }
    finally { stopPoll(); setBusy(null); }
  };
  // stop: the engine returns the best point found so far (optimiser) / the trials done so far
  const stop = () => { fetch("/api/design/stop", { method: "POST" }).catch(() => undefined); };
  const apply = () => {
    if (!opt) return;
    let s = scene;
    for (const [p, , best] of opt.variables) s = setPath(s, p, best);
    onApply(s);
  };
  const total = tab === "opt" ? st.maxEvals : 1 + 2 * st.tolerances.length + st.trials;

  const goalEditor = (
    <>
      <h4>Goals (merit = Σ weight·residual²)</h4>
      {st.goals.map((g, i) => {
        const q = QUANTITIES.find((x) => x[0] === g.quantity)!;
        const ids = q[2] === "detector" ? dets : els;
        return (
          <div key={i} className="item">
            <div className="head">
              <select value={g.quantity} onChange={(e) => { const nq = e.target.value as Quantity["quantity"]; const nk = QUANTITIES.find((x) => x[0] === nq)![2]; const list = nk === "detector" ? dets : els; setGoal(i, makeGoal(nq, nk === q[2] ? targetOf(g) : list[0]?.id ?? "", { ...g, scale: null })); }}>
                {QUANTITIES.map(([k, l]) => <option key={k} value={k}>{l}</option>)}
              </select>
              <button className="mini danger" onClick={() => upd({ goals: st.goals.filter((_, j) => j !== i) })}>✕</button>
            </div>
            <div className="head">
              <select value={targetOf(g)} onChange={(e) => setGoal(i, makeGoal(g.quantity, e.target.value, g))}>
                {!ids.some((x) => x.id === targetOf(g)) && <option value={targetOf(g)}>{targetOf(g)} (missing)</option>}
                {ids.map((x) => <option key={x.id} value={x.id}>{x.name || x.id}</option>)}
              </select>
              {g.quantity === "detector_centroid" && (
                <select value={g.axis} onChange={(e) => setGoal(i, { ...g, axis: Number(e.target.value) })}><option value={0}>x</option><option value={1}>y</option></select>
              )}
            </div>
            <div className="head">
              <select value={g.mode} onChange={(e) => setGoal(i, { ...g, mode: e.target.value as Goal["mode"] })}>{MODES.map(([k, l]) => <option key={k} value={k}>{l}</option>)}</select>
              {!["minimize", "maximize"].includes(g.mode) && <input title="value" value={g.value} onChange={(e) => setGoal(i, { ...g, value: Number(e.target.value) || 0 })} />}
              <input title="tolerance / scale (blank = auto)" placeholder="scale" value={g.scale ?? ""} onChange={(e) => setGoal(i, { ...g, scale: e.target.value === "" ? null : Number(e.target.value) })} />
              <input title="weight" value={g.weight} onChange={(e) => setGoal(i, { ...g, weight: Number(e.target.value) || 0 })} />
            </div>
          </div>
        );
      })}
      <button className="mini" onClick={addGoal} disabled={!scene.elements.length}>+ goal</button>
    </>
  );

  const picker = (verb: string, onAdd: () => void) => (
    <div className="row">
      {selected ? (
        <>
          <select value={pickPath} onChange={(e) => setPick(e.target.value)} style={{ flex: 1, minWidth: 0 }}>
            {ps.map(([p, l, v]) => <option key={p} value={p}>{selected.name || selected.id} · {l} ({fmt(v, 5)})</option>)}
          </select>
          <button className="mini" onClick={onAdd} disabled={!pickPath}>+ {verb}</button>
        </>
      ) : <span className="muted small">Select an element on the table to add its parameters.</span>}
    </div>
  );

  const pretty = (label: string) => scene.elements.reduce((l, e) => (e.name ? l.split(e.id).join(e.name) : l), label);
  const goalsTable = (ev: { goals: { label: string; value: number | null; residual: number | null; pass: boolean }[] }, other?: { goals: { value: number | null }[] }) => (
    <table className="tbl">
      <thead><tr><th>Goal</th>{other && <th>start</th>}<th>value</th><th>residual</th><th /></tr></thead>
      <tbody>{ev.goals.map((g, i) => <tr key={i}><td className="small">{pretty(g.label)}</td>{other && <td>{fmt(other.goals[i]?.value ?? NaN, 4)}</td>}<td>{fmt(g.value ?? NaN, 5)}</td><td>{fmt(g.residual ?? NaN, 3)}</td><td className={g.pass ? "lvl-ok" : "lvl-bad"}>{g.pass ? "✓" : "✗"}</td></tr>)}</tbody>
    </table>
  );

  return (
    <div className="design">
      <div className="row">
        <b>Design</b>
        <span className="seg">
          <button className={tab === "opt" ? "on" : ""} onClick={() => setTab("opt")}>Optimise</button>
          <button className={tab === "tol" ? "on" : ""} onClick={() => setTab("tol")}>Tolerance</button>
        </span>
      </div>

      {tab === "opt" ? (
        <>
          <h4>Variables</h4>
          {picker("variable", addVar)}
          {st.variables.map((v, i) => (
            <div key={v.path} className="item">
              <div className="head"><span className={`small ${missing(v.path) ? "lvl-bad" : ""}`} style={{ flex: 1 }}>{labelOf(scene, v.path)} = {fmt(getPath(scene, v.path) ?? NaN, 6)}</span><button className="mini danger" onClick={() => upd({ variables: st.variables.filter((_, j) => j !== i) })}>✕</button></div>
              <div className="head">
                <span className="small muted">min</span><input value={v.min} onChange={(e) => upd({ variables: st.variables.map((x, j) => (j === i ? { ...x, min: Number(e.target.value) } : x)) })} />
                <span className="small muted">max</span><input value={v.max} onChange={(e) => upd({ variables: st.variables.map((x, j) => (j === i ? { ...x, max: Number(e.target.value) } : x)) })} />
              </div>
            </div>
          ))}
          {goalEditor}
          <div className="row">
            <label className="small">max evals <input className="tiny" value={st.maxEvals} onChange={(e) => upd({ maxEvals: Math.max(5, Number(e.target.value) || 0) })} /></label>
            <label className="small">rays/source <input className="tiny" value={st.rays} onChange={(e) => upd({ rays: Math.max(100, Number(e.target.value) || 0) })} /></label>
          </div>
          {busy === "opt" ? <button className="danger-solid" onClick={stop}>■ Stop ({progress}/{total} evals)</button>
            : <button className="primary" disabled={!st.variables.length || !st.goals.length || !!busy} onClick={runOpt}>Optimise</button>}
          {err && <div className="warn small">{err}</div>}
          {opt && (
            <>
              <h4>Result — {opt.stopped}, {opt.evaluations} evaluations</h4>
              <div className="small">merit {fmt(opt.start.merit, 4)} → <b>{fmt(opt.best.merit, 4)}</b></div>
              <table className="tbl">
                <thead><tr><th>Variable</th><th>start</th><th>optimum</th></tr></thead>
                <tbody>{opt.variables.map(([p, a, b]) => <tr key={p}><td className="small">{labelOf(scene, p)}</td><td>{fmt(a, 6)}</td><td><b>{fmt(b, 6)}</b></td></tr>)}</tbody>
              </table>
              {goalsTable(opt.best, opt.start)}
              {opt.history.length > 1 && <LineChart height={120} xLabel="iteration" yLabel="best merit" logY={opt.history.every((h) => h > 0)} series={[{ name: "merit", x: opt.history.map((_, i) => i), y: opt.history, color: "var(--accent)" }]} />}
              <button className="primary" onClick={apply}>Apply optimum to setup</button>
            </>
          )}
          <div className="muted small">Bounded Nelder–Mead. Each evaluation is a full ray trace + beam caustic (wave optics off, fixed seed, so the merit is deterministic). Beam radius / divergence / waist goals use the noise-free second-moment caustic of the strongest laser path. Use ≥ a few thousand rays for detector goals.</div>
        </>
      ) : (
        <>
          <h4>Tolerances</h4>
          {picker("tolerance", addTol)}
          {st.tolerances.map((t, i) => (
            <div key={t.path} className="item">
              <div className="head"><span className={`small ${missing(t.path) ? "lvl-bad" : ""}`} style={{ flex: 1 }}>{labelOf(scene, t.path)}</span><button className="mini danger" onClick={() => upd({ tolerances: st.tolerances.filter((_, j) => j !== i) })}>✕</button></div>
              <div className="head">
                <span className="small muted">±</span><input value={t.delta} onChange={(e) => upd({ tolerances: st.tolerances.map((x, j) => (j === i ? { ...x, delta: Number(e.target.value) } : x)) })} />
                <select value={t.distribution} onChange={(e) => upd({ tolerances: st.tolerances.map((x, j) => (j === i ? { ...x, distribution: e.target.value as Tolerance["distribution"] } : x)) })}>
                  <option value="uniform">uniform (± = half-width)</option><option value="normal">normal (± = 1σ)</option>
                </select>
              </div>
            </div>
          ))}
          {goalEditor}
          <div className="muted small">A trial passes a goal when its residual is ≤ 1 (|value − target| ≤ scale, or within the ≤ / ≥ bound).</div>
          <div className="row">
            <label className="small">trials <input className="tiny" value={st.trials} onChange={(e) => upd({ trials: Math.max(1, Number(e.target.value) || 0) })} /></label>
            <label className="small">rays/source <input className="tiny" value={st.rays} onChange={(e) => upd({ rays: Math.max(100, Number(e.target.value) || 0) })} /></label>
          </div>
          {busy === "tol" ? <button className="danger-solid" onClick={stop}>■ Stop ({progress}/{total} evals)</button>
            : <button className="primary" disabled={!st.tolerances.length || !st.goals.length || !!busy} onClick={runTol}>Run tolerance analysis</button>}
          {err && <div className="warn small">{err}</div>}
          {tol && (
            <>
              <h4>Yield {fmt(100 * tol.yield_fraction, 3)} % <span className="muted small">({tol.trials.length} trials, {tol.stopped})</span></h4>
              <table className="tbl">
                <thead><tr><th>Goal</th><th>nominal</th><th>mean ± σ</th><th>5–95 %</th><th>yield</th></tr></thead>
                <tbody>{tol.stats.map((s, i) => <tr key={i}><td className="small">{pretty(s.label)}</td><td>{fmt(s.nominal ?? NaN, 4)}</td><td>{fmt(s.mean, 4)} ± {fmt(s.std, 2)}</td><td>{fmt(s.p5 ?? NaN, 3)} … {fmt(s.p95 ?? NaN, 3)}</td><td>{fmt(100 * s.yield_fraction, 3)} %</td></tr>)}</tbody>
              </table>
              <h4>Sensitivities (one at a time, ±δ)</h4>
              <table className="tbl">
                <thead><tr><th>Parameter</th><th>δ</th>{st.goals.map((_, i) => <th key={i}>goal {i + 1} at −δ / +δ</th>)}<th>Δmerit</th></tr></thead>
                <tbody>{tol.sensitivities.map((s) => <tr key={s.path}><td className="small">{labelOf(scene, s.path)}</td><td>{fmt(s.delta, 3)}</td>{s.minus.map((m, i) => <td key={i}>{fmt(m ?? NaN, 4)} / {fmt(s.plus[i] ?? NaN, 4)}</td>)}<td><b>{fmt(s.d_merit, 3)}</b></td></tr>)}</tbody>
              </table>
              {tol.stats.map((s, gi) => {
                const v = tol.trials.map((t) => t[gi]).filter((x): x is number => x != null && isFinite(x)).sort((a, b) => a - b);
                return v.length > 1 ? <LineChart key={gi} height={110} xLabel={pretty(s.label)} yLabel="cumulative fraction" series={[{ name: "CDF", x: v, y: v.map((_, i) => (i + 1) / v.length), color: "var(--accent)" }]} /> : null;
              })}
            </>
          )}
          <div className="muted small">Perturbations are applied around the current setup with a fixed seed; the sensitivity table is sorted by merit change, so the dominant tolerance is on top.{result ? "" : " Run the setup once first to check that the goals resolve."}</div>
        </>
      )}
    </div>
  );
}
