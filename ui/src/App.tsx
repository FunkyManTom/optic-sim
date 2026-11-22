import { useCallback, useEffect, useRef, useState } from "react";
import type { Element, Scene, SimResult } from "./types";
import { api, fromJson, toJson } from "./api";
import { instantiate, newId, type Preset } from "./presets";
import { EXAMPLES } from "./examples";
import TableView from "./TableView";
import View3D from "./View3D";
import Inspector, { Num, Sel, type Catalog } from "./Inspector";
import Results from "./Results";
import Palette from "./Palette";
import ImportDialog, { type ImportOutcome } from "./ImportDialog";
import { loadLibrary, saveLibrary, type LibraryPart } from "./library";
import { DEFAULT_WAVE } from "./types";
import Design from "./Design";
import { budgetCsv, causticCsv, detectorCsv, download, reportHtml, resultJson, safetyCsv, viewPng } from "./exports";

const STORE = "optic-sim-scene-v1";

function loadInitial(): Scene {
  try {
    const s = localStorage.getItem(STORE);
    if (s) return fromJson<Scene>(s);
  } catch { /* storage unavailable */ }
  return EXAMPLES[0].make();
}

export default function App() {
  const [scene, setScene] = useState<Scene>(loadInitial);
  const [past, setPast] = useState<Scene[]>([]);
  const [future, setFuture] = useState<Scene[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [result, setResult] = useState<SimResult | null>(null);
  const [running, setRunning] = useState(false);
  const [runStart, setRunStart] = useState(0);
  const [, setTick] = useState(0);
  const [notice, setNotice] = useState<string | null>(null);
  useEffect(() => {
    if (!running) return;
    const t = setInterval(() => setTick((x) => x + 1), 500);
    return () => clearInterval(t);
  }, [running]);
  const [error, setError] = useState<string | null>(null);
  const [autoRun, setAutoRun] = useState(true);
  const [view, setView] = useState<"2d" | "3d">("2d");
  const [showRays, setShowRays] = useState(true);
  const [showGhosts, setShowGhosts] = useState(true);
  const [showCaustic, setShowCaustic] = useState(true);
  const [causticMag, setCausticMag] = useState(5);
  const [snap, setSnap] = useState(true);
  const [cat, setCat] = useState<Catalog>({ optical: [], thermal: [] });
  const [dragging, setDragging] = useState(false);
  const [fitKey, setFitKey] = useState(1);
  const [showSettings, setShowSettings] = useState(false);
  const [designOpen, setDesignOpen] = useState(false);
  const [exportOpen, setExportOpen] = useState(false);
  const dragPreset = useRef<Preset | null>(null);
  const [paletteOpen, setPaletteOpen] = useState(true);
  const [importOpen, setImportOpen] = useState(false);
  const [library, setLibrary] = useState<LibraryPart[]>(loadLibrary);
  const abort = useRef<AbortController | null>(null);
  const lastCommitted = useRef<Scene>(scene);

  useEffect(() => { api.materials().then(setCat).catch((e) => setError(`Cannot reach the engine server: ${e}`)); }, []);
  useEffect(() => { try { localStorage.setItem(STORE, toJson(scene)); } catch { /* ignore */ } }, [scene]);

  const run = useCallback(async (s: Scene, preview: boolean) => {
    abort.current?.abort();
    const ctl = new AbortController();
    abort.current = ctl;
    setRunning(true);
    setRunStart(performance.now());
    setNotice(null);
    try {
      // live preview while dragging: fewer rays and no wave optics (it runs on release)
      const sc = preview ? { ...s, settings: { ...s.settings, rays_per_source: Math.min(s.settings.rays_per_source, 15000), wave: { ...DEFAULT_WAVE, ...(s.settings.wave ?? {}), enabled: false } } } : s;
      const r = await api.simulate(sc, ctl.signal);
      if (!ctl.signal.aborted) { setResult(r); setError(null); }
    } catch (e) {
      // a newer request supersedes this one (the server cancels it): not an error
      const msg = String(e).replace(/^Error: /, "");
      if (!ctl.signal.aborted && !msg.includes("superseded") && !msg.includes("stopped by user")) setError(msg);
    } finally {
      if (abort.current === ctl) setRunning(false);
    }
  }, []);

  // auto-run (debounced); cheap preview while dragging
  useEffect(() => {
    if (!autoRun) return;
    const t = setTimeout(() => run(scene, dragging), dragging ? 30 : 200);
    return () => clearTimeout(t);
  }, [scene, autoRun, dragging, run]);

  const stopRun = () => {
    fetch("/api/stop", { method: "POST" }).catch(() => undefined);
    abort.current?.abort();
    setRunning(false);
    setNotice("Simulation stopped — press Run to start again");
  };

  const commit = (next: Scene) => {
    setPast((p) => [...p.slice(-100), lastCommitted.current]);
    setFuture([]);
    lastCommitted.current = next;
    setScene(next);
  };
  const updateEl = (id: string, patch: Partial<Element>, isCommit = true) => {
    const next = { ...scene, elements: scene.elements.map((e) => (e.id === id ? ({ ...e, ...patch } as Element) : e)) };
    if (isCommit) { commit(next); setDragging(false); }
    else { setScene(next); setDragging(true); }
  };
  const undo = () => {
    if (!past.length) return;
    setFuture((f) => [lastCommitted.current, ...f]);
    const prev = past[past.length - 1];
    setPast((p) => p.slice(0, -1));
    lastCommitted.current = prev;
    setScene(prev);
  };
  const redo = () => {
    if (!future.length) return;
    setPast((p) => [...p, lastCommitted.current]);
    const nx = future[0];
    setFuture((f) => f.slice(1));
    lastCommitted.current = nx;
    setScene(nx);
  };
  const addPreset = (p: Preset, pos?: [number, number]) => {
    const maxX = scene.elements.reduce((m, e) => Math.max(m, e.position[0]), -50);
    const el = instantiate(p, pos ? [pos[0], pos[1], 0] : [Math.round((maxX + 50) / 12.5) * 12.5, 0, 0]);
    commit({ ...scene, elements: [...scene.elements, el] });
    setSelected(el.id);
  };
  const mergeMaterials = (mats: unknown[], base: Scene): unknown[] => {
    const out = [...base.materials];
    for (const m of mats as { name: string }[]) {
      const i = out.findIndex((x) => (x as { name: string }).name?.toLowerCase() === m.name.toLowerCase());
      if (i >= 0) out[i] = m; else out.push(m);
    }
    return out;
  };
  const addLibraryPart = (part: LibraryPart, pos?: [number, number]) => {
    const maxX = scene.elements.reduce((m, e) => Math.max(m, e.position[0]), -50);
    const el = { id: newId(part.data.kind), name: part.label, enabled: true, position: pos ? [pos[0], pos[1], 0] : [Math.round((maxX + 50) / 12.5) * 12.5, 0, 0], yaw: 0, pitch: 0, roll: 0, ...structuredClone(part.data) } as Element;
    commit({ ...scene, materials: mergeMaterials(part.materials, scene), elements: [...scene.elements, el] });
    setSelected(el.id);
  };
  const onImported = (o: ImportOutcome) => {
    setImportOpen(false);
    let next = { ...scene, materials: mergeMaterials(o.materials, scene) };
    if (o.data) {
      const maxX = scene.elements.reduce((m, e) => Math.max(m, e.position[0]), -50);
      const el = { id: newId("assembly"), name: o.label, enabled: true, position: [Math.round((maxX + 50) / 12.5) * 12.5, 0, 0], yaw: 0, pitch: 0, roll: 0, ...o.data } as Element;
      next = { ...next, elements: [...next.elements, el] };
      setSelected(el.id);
      if (o.saveToLibrary) {
        const lib = [...library, { key: newId("lib"), label: o.label, hint: o.hint, data: o.data, materials: o.materials }];
        const err = saveLibrary(lib);
        if (err) setError(err);
        setLibrary(lib);
      }
    }
    commit(next);
  };
  const removeSel = () => {
    if (!selected) return;
    commit({ ...scene, elements: scene.elements.filter((e) => e.id !== selected) });
    setSelected(null);
  };
  const duplicate = () => {
    const e = scene.elements.find((q) => q.id === selected);
    if (!e) return;
    const c = { ...structuredClone(e), id: newId(e.kind), name: `${e.name} copy`, position: [e.position[0] + 25, e.position[1] + 25, e.position[2]] as [number, number, number] };
    commit({ ...scene, elements: [...scene.elements, c] });
    setSelected(c.id);
  };

  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => {
      const tag = (ev.target as HTMLElement).tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      const sel = scene.elements.find((e) => e.id === selected);
      if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "z") { ev.preventDefault(); ev.shiftKey ? redo() : undo(); return; }
      if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "y") { ev.preventDefault(); redo(); return; }
      if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "d") { ev.preventDefault(); duplicate(); return; }
      if (!ev.ctrlKey && !ev.metaKey && !ev.altKey && ev.key.toLowerCase() === "f") { ev.preventDefault(); setFitKey((k) => k + 1); return; }
      if (!sel) return;
      if (ev.key === "Delete" || ev.key === "Backspace") { removeSel(); return; }
      const step = ev.shiftKey ? 10 : 1;
      if (ev.key === "r" || ev.key === "R") updateEl(sel.id, { yaw: sel.yaw + (ev.shiftKey ? -1 : 1) * (ev.altKey ? 1 : 15) });
      const mv: Record<string, [number, number]> = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, step], ArrowDown: [0, -step] };
      if (mv[ev.key]) { ev.preventDefault(); updateEl(sel.id, { position: [sel.position[0] + mv[ev.key][0], sel.position[1] + mv[ev.key][1], sel.position[2]] }); }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const save = () => {
    const blob = new Blob([JSON.stringify(JSON.parse(toJson(scene)), null, 2)], { type: "application/json" });
    const a = document.createElement("a");
    a.href = URL.createObjectURL(blob);
    a.download = "optic-setup.json";
    a.click();
  };
  const load = (f: File) => f.text().then((t) => { commit(fromJson<Scene>(t)); setSelected(null); setFitKey((k) => k + 1); }).catch((e) => setError(String(e)));

  const selEl = scene.elements.find((e) => e.id === selected) ?? null;
  const st = scene.settings;
  const setSettings = (p: Partial<Scene["settings"]>) => commit({ ...scene, settings: { ...st, ...p } });
  const wv = { ...DEFAULT_WAVE, ...(st.wave ?? {}) };
  const setWave = (p: Partial<typeof wv>) => setSettings({ wave: { ...wv, ...p } });

  return (
    <div className="app">
      <header>
        <b className="brand">Optic Sim</b>
        <select value="" onChange={(e) => { const ex = EXAMPLES[Number(e.target.value)]; if (ex) { commit(ex.make()); setSelected(null); setFitKey((k) => k + 1); } }}>
          <option value="">Examples…</option>
          {EXAMPLES.map((ex, i) => <option key={ex.name} value={i}>{ex.name}</option>)}
        </select>
        <button onClick={() => { commit({ ...scene, elements: [] }); setSelected(null); }}>New</button>
        <button onClick={save}>Save</button>
        <label className="btn">Load<input type="file" accept=".json" hidden onChange={(e) => e.target.files?.[0] && load(e.target.files[0])} /></label>
        <button onClick={undo} disabled={!past.length} title="Ctrl+Z">↶</button>
        <button onClick={redo} disabled={!future.length} title="Ctrl+Y">↷</button>
        <span className="sep" />
        <button className={view === "2d" ? "on" : ""} onClick={() => setView("2d")}>Table 2D</button>
        <button className={view === "3d" ? "on" : ""} onClick={() => setView("3d")}>3D</button>
        <span className="sep" />
        <label><input type="checkbox" checked={showRays} onChange={(e) => setShowRays(e.target.checked)} /> rays</label>
        <label><input type="checkbox" checked={showGhosts} onChange={(e) => setShowGhosts(e.target.checked)} /> ghosts</label>
        <label><input type="checkbox" checked={showCaustic} onChange={(e) => setShowCaustic(e.target.checked)} /> beam ×</label>
        <input className="tiny" type="number" min={1} max={1000} value={causticMag} onChange={(e) => setCausticMag(Math.max(1, Number(e.target.value)))} title="Beam-envelope magnification" />
        <button onClick={() => setFitKey((k) => k + 1)} title="Zoom to fit all elements (F)">⤢ fit</button>
        <label><input type="checkbox" checked={snap} onChange={(e) => setSnap(e.target.checked)} /> snap</label>
        <span className="grow" />
        <button className={designOpen ? "on" : ""} onClick={() => setDesignOpen((v) => !v)} title="Optimisation and tolerancing">Design</button>
        <span className="export-menu">
          <button onClick={() => setExportOpen((v) => !v)}>Export ▾</button>
          {exportOpen && (
            <div className="menu" onMouseLeave={() => setExportOpen(false)} onClick={() => setExportOpen(false)}>
              <button onClick={save}>Setup (JSON)</button>
              <button disabled={!result} onClick={() => result && download("optic-report.html", reportHtml(scene, result), "text/html")}>Report (printable HTML)</button>
              <button onClick={() => { const p = viewPng(); if (p) fetch(p).then((r) => r.blob()).then((b) => download(`optic-view-${view}.png`, b)); }}>View image (PNG)</button>
              <button disabled={!result} onClick={() => result && download("optic-results.json", resultJson(result), "application/json")}>All results (JSON)</button>
              <button disabled={!result} onClick={() => result && download("power-budget.csv", budgetCsv(result, scene.elements), "text/csv")}>Power budget (CSV)</button>
              <button disabled={!result?.detectors.length} onClick={() => {
                if (!result) return;
                const d = result.detectors.find((x) => x.id === selected) ?? result.detectors[0];
                download(`detector-${d.id}-rays.csv`, detectorCsv(d), "text/csv");
                const w = result.wave.detectors.find((x) => x.id === d.id);
                if (w) download(`detector-${d.id}-wave.csv`, detectorCsv({ ...d, power_w: w.power_w, centroid_mm: w.centroid_mm, w_2sigma_mm: w.w_2sigma_mm }, w.irradiance, "wave optics"), "text/csv");
              }}>Detector map (CSV, selected)</button>
              <button disabled={!result?.caustics.length} onClick={() => result && download("beam-caustics.csv", causticCsv(result), "text/csv")}>Beam caustics (CSV)</button>
              <button disabled={!result?.safety} onClick={() => result && download("safety.csv", safetyCsv(result, scene.elements), "text/csv")}>Safety checks (CSV)</button>
            </div>
          )}
        </span>
        <button onClick={() => setShowSettings((v) => !v)} className={showSettings ? "on" : ""}>Settings</button>
        <label><input type="checkbox" checked={autoRun} onChange={(e) => setAutoRun(e.target.checked)} /> auto</label>
        {running ? (
          <button className="danger-solid" onClick={stopRun} title="Stop the running simulation">■ Stop ({((performance.now() - runStart) / 1000).toFixed(0)} s)</button>
        ) : (
          <button className="primary" onClick={() => run(scene, false)}>Run</button>
        )}
      </header>
      {showSettings && (
        <div className="settings">
          <Num label="Rays per source" value={st.rays_per_source} onChange={(v) => setSettings({ rays_per_source: Math.max(1, Math.round(v)) })} />
          <Sel label="Mode" value={st.mode} options={[["split", "Split (deterministic ghosts)"], ["monte_carlo", "Monte Carlo"]]} onChange={(v) => setSettings({ mode: v })} />
          <Num label="Min relative power" value={st.min_relative_power} onChange={(v) => setSettings({ min_relative_power: v })} />
          <Num label="Roulette below" value={st.roulette_relative_power ?? 0} onChange={(v) => setSettings({ roulette_relative_power: Math.max(0, v) })} title="Split mode: branches weaker than this fraction of the launched ray continue by Russian roulette (unbiased, much faster for scenes with many partially reflecting surfaces; e.g. 1e-4). 0 = trace every branch." />
          <Num label="Max interactions" value={st.max_depth} onChange={(v) => setSettings({ max_depth: Math.round(v) })} />
          <Num label="Displayed rays / source" value={st.record_rays} onChange={(v) => setSettings({ record_rays: Math.round(v) })} />
          <Num label="Seed" value={st.seed} onChange={(v) => setSettings({ seed: Math.round(v) })} />
          <Num label="Time limit" unit="s" value={st.max_seconds ?? 60} onChange={(v) => setSettings({ max_seconds: Math.max(1, v) })} title="The server stops a simulation that runs longer than this" />
          <Sel label="Ambient medium" value={scene.ambient} options={[["Air", "Air (15 °C, 1 atm)"], ["Vacuum", "Vacuum"], ["Water", "Water"]]} onChange={(v) => commit({ ...scene, ambient: v })} />
          <div className="settings-sep">Wave optics (interference & diffraction)</div>
          <Sel label="Wave optics" value={wv.enabled ? "on" : "off"} options={[["on", "On (lasers)"], ["off", "Off"]]} onChange={(v) => setWave({ enabled: v === "on" })} />
          <Sel label="Field grid" value={String(wv.grid)} options={[["128", "128²"], ["256", "256²"], ["512", "512²"], ["1024", "1024²"], ["2048", "2048²"]]} onChange={(v) => setWave({ grid: Number(v) })} />
          <Num label="Max coherent paths" value={wv.max_paths} onChange={(v) => setWave({ max_paths: Math.max(1, Math.round(v)) })} />
          <Num label="Min path power" value={wv.min_path_power} onChange={(v) => setWave({ min_path_power: v })} />
          <Num label="λ samples (0 = auto)" value={wv.wavelengths} onChange={(v) => setWave({ wavelengths: Math.max(0, Math.round(v)) })} />
          <Num label="M² realisations" value={wv.realizations} onChange={(v) => setWave({ realizations: Math.max(1, Math.round(v)) })} />
          <Num label="Grid fill (0 = auto)" value={wv.fill} onChange={(v) => setWave({ fill: Math.max(0, v) })} />
          <div className="settings-sep">Air-breakdown thresholds</div>
          <Sel label="Thresholds" value={st.breakdown ? "custom" : "auto"} options={[["auto", "Automatic (pulse duration, λ)"], ["custom", "Custom"]]}
            onChange={(v) => setSettings({ breakdown: v === "custom" ? { likely_w_cm2: 2e11, caution_w_cm2: 2e9 } : null })} />
          {st.breakdown && (
            <>
              <Num label="Breakdown likely" unit="W/cm²" value={st.breakdown.likely_w_cm2} onChange={(v) => setSettings({ breakdown: { ...st.breakdown!, likely_w_cm2: v } })} />
              <Num label="Caution" unit="W/cm²" value={st.breakdown.caution_w_cm2} onChange={(v) => setSettings({ breakdown: { ...st.breakdown!, caution_w_cm2: v } })} />
            </>
          )}
        </div>
      )}
      {importOpen && <ImportDialog optical={cat.optical} sceneMaterials={scene.materials} onClose={() => setImportOpen(false)} onDone={onImported} />}
      <main style={{ gridTemplateColumns: `${paletteOpen ? "240px" : "36px"} minmax(0, 1fr) ${designOpen ? 400 : 340}px` }}>
        {paletteOpen ? (
          <Palette elements={scene.elements} selected={selected} onSelect={setSelected} onAdd={(p) => addPreset(p)} onDragPreset={(p) => (dragPreset.current = p)}
            onToggle={(id) => updateEl(id, { enabled: !scene.elements.find((e) => e.id === id)!.enabled })}
            library={library} onAddLibrary={(l) => addLibraryPart(l)}
            onDeleteLibrary={(l) => { const lib = library.filter((x) => x.key !== l.key); saveLibrary(lib); setLibrary(lib); }}
            onImport={() => setImportOpen(true)} onCollapse={() => setPaletteOpen(false)} />
        ) : (
          <aside className="palette rail">
            <button title="Show components" onClick={() => setPaletteOpen(true)}>»</button>
            <button title="Import part" onClick={() => setImportOpen(true)}>⇪</button>
          </aside>
        )}
        <section className="center">
          <div className="viewport">
            {view === "2d" ? (
              <TableView elements={scene.elements} result={result} selected={selected} onSelect={setSelected} onChange={updateEl}
                snap={snap} showRays={showRays} showCaustic={showCaustic} causticMag={causticMag} showGhosts={showGhosts} fitKey={fitKey}
                dropPreset={(x, y) => {
                  const p = dragPreset.current;
                  dragPreset.current = null;
                  if (!p) return;
                  const lib = library.find((l) => l.label === p.label && p.category === "My parts");
                  if (lib) addLibraryPart(lib, [x, y]); else addPreset(p, [x, y]);
                }} />
            ) : (
              <View3D elements={scene.elements} result={result} selected={selected} showGhosts={showGhosts} />
            )}
            {error && <div className="error-banner">{error}</div>}
            {running && (
              <div className="busy">
                simulating… {((performance.now() - runStart) / 1000).toFixed(0)} s · <a href="#" onClick={(e) => { e.preventDefault(); stopRun(); }}>stop</a>
              </div>
            )}
            {notice && !running && <div className="busy">{notice}</div>}
          </div>
          <Results result={result} elements={scene.elements} selected={selected} onSelect={setSelected} />
        </section>
        <aside className="side">
          {designOpen ? (
            <Design scene={scene} result={result} selected={selEl} onApply={(s) => commit(s)} />
          ) : selEl ? (
            <Inspector key={selEl.id} el={selEl} cat={cat} onChange={(p) => updateEl(selEl.id, p)} onDelete={removeSel} onDuplicate={duplicate} />
          ) : (
            <div className="pad muted">
              <p>Select an element to edit it, or add one from the left (click, or drag onto the table).</p>
              <p><b>Table:</b> drag to move (snaps to 12.5 mm; hold Shift for 1 mm), blue handle rotates (7.5° snap), wheel zooms, drag empty space to pan.</p>
              <p><b>Keys:</b> R / Shift+R rotate ±15° (Alt: 1°), arrows nudge 1 mm (Shift: 10), Del removes, Ctrl+D duplicates, Ctrl+Z / Y undo / redo, F zooms to fit.</p>
              <p><b>Conventions:</b> table X/Y, Z up, mm. Each element's dashed arrow is its local +z axis; light is expected to arrive travelling along it. Mirrors reflect light arriving that way.</p>
            </div>
          )}
        </aside>
      </main>
    </div>
  );
}
