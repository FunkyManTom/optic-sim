import { useCallback, useEffect, useRef, useState } from "react";
import type { CoatingLibrary, Element, Scene, SimResult } from "./types";
import { api, CLIENT_ID, fromJson, toJson } from "./api";
import { instantiate, newId, type Preset } from "./presets";
import { EXAMPLES } from "./examples";
import TableView, { DEFAULT_PREFS, type ViewPrefs } from "./TableView";
import View3D from "./View3D";
import Inspector, { type Catalog } from "./Inspector";
import SettingsDialog from "./SettingsDialog";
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
  // view preferences (persisted per browser)
  const [prefs, setPrefsState] = useState<ViewPrefs>(() => {
    try { return { ...DEFAULT_PREFS, ...JSON.parse(localStorage.getItem("optic-sim-view") ?? "{}") }; } catch { return DEFAULT_PREFS; }
  });
  const setPrefs = (p: Partial<ViewPrefs>) => setPrefsState((o) => { const n = { ...o, ...p }; try { localStorage.setItem("optic-sim-view", JSON.stringify(n)); } catch { /* ignore */ } return n; });
  const [viewOpen, setViewOpen] = useState(false);
  // UI theme (dark default), remembered per browser
  const [theme, setTheme] = useState<"dark" | "light">(() => { try { return localStorage.getItem("optic-sim-theme") === "light" ? "light" : "dark"; } catch { return "dark"; } });
  useEffect(() => {
    document.documentElement.dataset.theme = theme;
    try { localStorage.setItem("optic-sim-theme", theme); } catch { /* ignore */ }
  }, [theme]);
  const [measure, setMeasure] = useState(false);
  const [helpOpen, setHelpOpen] = useState(false);
  const [focus, setFocus] = useState<{ x: number; y: number; key: number } | null>(null);
  const [toast, setToast] = useState<string | null>(null);
  const [resultsH, setResultsH] = useState<number>(() => Number(localStorage.getItem("optic-sim-results-h")) || Math.round(Math.min(300, window.innerHeight * 0.35)));
  const [resultsOpen, setResultsOpen] = useState(true);
  const locate = (pos: [number, number, number] | null, id: string | null) => {
    if (id) setSelected(id);
    const e = id ? scene.elements.find((x) => x.id === id) : null;
    const q = pos ?? (e ? e.position : null);
    if (q) setFocus({ x: q[0], y: q[1], key: Date.now() });
  };
  const replaced = (what: string) => {
    setToast(what);
    window.setTimeout(() => setToast((t) => (t === what ? null : t)), 9000);
  };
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

  const [coatLib, setCoatLib] = useState<CoatingLibrary | null>(null);
  const [coatAsk, setCoatAsk] = useState(false);
  const [coatBusy, setCoatBusy] = useState(false);
  useEffect(() => { api.materials().then((m) => setCat((c) => ({ ...c, ...m }))).catch((e) => setError(`Cannot reach the engine server: ${e}`)); }, []);
  useEffect(() => {
    api.coatings().then((l) => { setCoatLib(l); setCat((c) => ({ ...c, coatings: l.coatings })); if (l.missing.length) setCoatAsk(true); }).catch(() => undefined);
  }, []);
  const downloadCoatings = async () => {
    setCoatBusy(true);
    try {
      const l = await api.downloadCoatings();
      setCoatLib(l);
      setCat((c) => ({ ...c, coatings: l.coatings }));
      if (!l.missing.length) setCoatAsk(false);
    } catch (e) { setError(`Coating download failed: ${e}`); }
    finally { setCoatBusy(false); }
  };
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
    fetch("/api/stop", { method: "POST", headers: { "x-client-id": CLIENT_ID } }).catch(() => undefined);
    abort.current?.abort();
    setRunning(false);
    setNotice("Simulation stopped — press Run to start again");
  };

  // State updaters run lazily (at the next render), after lastCommitted.current has moved on:
  // capture the value first.
  const commit = (next: Scene) => {
    const prevScene = lastCommitted.current;
    setPast((p) => [...p.slice(-100), prevScene]);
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
    const cur = lastCommitted.current;
    setFuture((f) => [cur, ...f]);
    const prev = past[past.length - 1];
    setPast((p) => p.slice(0, -1));
    lastCommitted.current = prev;
    setScene(prev);
  };
  const redo = () => {
    if (!future.length) return;
    const cur = lastCommitted.current;
    setPast((p) => [...p, cur]);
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
      if (ev.key === "Escape") { setMeasure(false); setHelpOpen(false); setViewOpen(false); setSelected(null); return; }
      if (ev.key === "?") { setHelpOpen((v) => !v); return; }
      if (!ev.ctrlKey && !ev.metaKey && !ev.altKey && ev.key.toLowerCase() === "m") { setMeasure((v) => !v); return; }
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
  const load = (f: File) => f.text().then((t) => { commit(fromJson<Scene>(t)); setSelected(null); setFitKey((k) => k + 1); replaced(`Loaded ${f.name}`); }).catch((e) => setError(String(e)));

  const selEl = scene.elements.find((e) => e.id === selected) ?? null;
  // the engine prefixes element errors with "name (id): "
  const errorId = error ? scene.elements.find((e) => error.includes(`(${e.id}):`))?.id ?? null : null;
  const st = scene.settings;
  const setSettings = (p: Partial<Scene["settings"]>) => commit({ ...scene, settings: { ...st, ...p } });

  return (
    <div className="app">
      <header>
        <b className="brand">Optic Sim</b>
        <select value="" onChange={(e) => { const ex = EXAMPLES[Number(e.target.value)]; if (ex) { commit(ex.make()); setSelected(null); setFitKey((k) => k + 1); replaced(`Loaded example “${ex.name}”`); } }}>
          <option value="">Examples…</option>
          {EXAMPLES.map((ex, i) => <option key={ex.name} value={i}>{ex.name}</option>)}
        </select>
        <button onClick={() => { commit({ ...scene, elements: [] }); setSelected(null); replaced("Started a new, empty table"); }}>New</button>
        <button onClick={save}>Save</button>
        <label className="btn">Load<input type="file" accept=".json" hidden onChange={(e) => e.target.files?.[0] && load(e.target.files[0])} /></label>
        <button onClick={undo} disabled={!past.length} title="Ctrl+Z">↶</button>
        <button onClick={redo} disabled={!future.length} title="Ctrl+Y">↷</button>
        <span className="sep" />
        <button className={view === "2d" ? "on" : ""} onClick={() => setView("2d")}>Table 2D</button>
        <button className={view === "3d" ? "on" : ""} onClick={() => setView("3d")}>3D</button>
        <span className="sep" />
        <span className="export-menu">
          <button className={viewOpen ? "on" : ""} onClick={() => setViewOpen((v) => !v)} title="What is drawn on the table">View ▾</button>
          {viewOpen && (
            <div className="menu view-menu" onMouseLeave={() => setViewOpen(false)}>
              <label><input type="checkbox" checked={prefs.rays} onChange={(e) => setPrefs({ rays: e.target.checked })} /> Rays</label>
              <label><input type="checkbox" checked={prefs.ghostRays} onChange={(e) => setPrefs({ ghostRays: e.target.checked })} /> Ghost rays (weaker branches)</label>
              <label><input type="checkbox" checked={prefs.envelope} onChange={(e) => setPrefs({ envelope: e.target.checked })} /> Beam envelope ×
                <input className="tiny" type="number" min={1} max={1000} value={prefs.envMag} onChange={(e) => setPrefs({ envMag: Math.max(1, Number(e.target.value)) })} /></label>
              <label><input type="checkbox" checked={prefs.waists} onChange={(e) => setPrefs({ waists: e.target.checked })} /> Beam waists with size</label>
              <div className="menu-row">Focal points
                <select value={prefs.focal} onChange={(e) => setPrefs({ focal: e.target.value as ViewPrefs["focal"] })}>
                  <option value="selected">selected / hovered element</option><option value="all">all elements</option><option value="off">off</option>
                </select>
              </div>
              <label><input type="checkbox" checked={prefs.powers} onChange={(e) => setPrefs({ powers: e.target.checked })} /> Power on detectors and absorbers</label>
              <label><input type="checkbox" checked={prefs.safety} onChange={(e) => setPrefs({ safety: e.target.checked })} /> Safety markers (breakdown, ghost foci)</label>
              <label><input type="checkbox" checked={prefs.labels} onChange={(e) => setPrefs({ labels: e.target.checked })} /> Element names</label>
              <hr />
              <label><input type="checkbox" checked={prefs.snap} onChange={(e) => setPrefs({ snap: e.target.checked })} /> Snap to grid (12.5 mm, 7.5°)</label>
              <label><input type="checkbox" checked={prefs.beamSnap} onChange={(e) => setPrefs({ beamSnap: e.target.checked })} /> Snap onto beams while dragging (Alt: off)</label>
              <hr />
              <button onClick={() => { setMeasure((v) => !v); setViewOpen(false); }}>{measure ? "Stop measuring" : "📏 Measure distance (M)"}</button>
              <button onClick={() => { setHelpOpen(true); setViewOpen(false); }}>⌨ Shortcuts (?)</button>
            </div>
          )}
        </span>
        <button onClick={() => setFitKey((k) => k + 1)} title="Zoom to fit all elements (F)">⤢ fit</button>
        <button className={measure ? "on" : ""} onClick={() => setMeasure((v) => !v)} title="Measure distance and angle (M)">📏</button>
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
        <button onClick={() => setTheme((t) => (t === "dark" ? "light" : "dark"))} title={theme === "dark" ? "Switch to light mode" : "Switch to dark mode"}>{theme === "dark" ? "☀" : "☾"}</button>
        <label><input type="checkbox" checked={autoRun} onChange={(e) => setAutoRun(e.target.checked)} /> auto</label>
        {running ? (
          <button className="danger-solid" onClick={stopRun} title="Stop the running simulation">■ Stop ({((performance.now() - runStart) / 1000).toFixed(0)} s)</button>
        ) : (
          <button className="primary" onClick={() => run(scene, false)}>Run</button>
        )}
      </header>
      {showSettings && <SettingsDialog scene={scene} onSettings={setSettings} onAmbient={(a) => commit({ ...scene, ambient: a })} onClose={() => setShowSettings(false)} />}
      {coatAsk && coatLib && (
        <div className="modal-bg" onClick={() => !coatBusy && setCoatAsk(false)}>
          <div className="modal" style={{ width: "min(560px, 100%)" }} onClick={(e) => e.stopPropagation()}>
            <div className="modal-head"><b>Vendor coating data missing</b></div>
            <div>
              {coatLib.missing.length} of {coatLib.missing.length + coatLib.coatings.length} Thorlabs coating raw-data files are not in <code>{coatLib.dir}</code>.
              They are vendor data and are not shipped with Optic Sim. Download them from media.thorlabs.com (≈ 3 MB in total) so the measured coatings can be chosen in the coating editor?
            </div>
            <ul className="small muted coat-list">{coatLib.missing.map((m) => <li key={m.file} title={m.url}>{m.label}</li>)}</ul>
            {coatLib.failed?.length ? <div className="error small">{coatLib.failed.join(" · ")}</div> : null}
            <div className="modal-foot">
              <button disabled={coatBusy} onClick={() => setCoatAsk(false)}>Not now</button>
              <button className="primary" disabled={coatBusy} onClick={downloadCoatings}>{coatBusy ? "Downloading…" : "Download"}</button>
            </div>
          </div>
        </div>
      )}
      {helpOpen && (
        <div className="modal-bg" onClick={() => setHelpOpen(false)}>
          <div className="modal" style={{ width: "min(560px, 100%)" }} onClick={(e) => e.stopPropagation()}>
            <div className="modal-head"><b>Shortcuts</b><button onClick={() => setHelpOpen(false)}>✕</button></div>
            <table className="tbl"><tbody>
              {[["Drag element", "move (12.5 mm grid; Shift: 1 mm; near a beam: snaps onto it and aligns; Alt: free)"], ["Blue handle", "rotate (7.5° steps; Shift: free)"], ["Click again", "select the next element under the cursor"],
                ["Drag empty table", "pan"], ["Wheel", "zoom"], ["F", "zoom to fit"], ["R / Shift+R", "rotate selected ±15° (Alt: 1°)"], ["Arrows", "nudge 1 mm (Shift: 10 mm)"],
                ["Del", "delete selected"], ["Ctrl+D", "duplicate"], ["Ctrl+Z / Ctrl+Y", "undo / redo"], ["M", "measuring tool"], ["Esc", "deselect, stop measuring"], ["?", "this overview"],
                ["Number fields", "wheel or ↑/↓ while focused: step (Shift ×10, Alt ÷10)"]].map(([k, v]) => <tr key={k}><td><b>{k}</b></td><td>{v}</td></tr>)}
            </tbody></table>
          </div>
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
                prefs={prefs} fitKey={fitKey} focus={focus} measure={measure} onMeasureEnd={() => setMeasure(false)} errorId={errorId} theme={theme}
                dropPreset={(x, y) => {
                  const p = dragPreset.current;
                  dragPreset.current = null;
                  if (!p) return;
                  const lib = library.find((l) => l.label === p.label && p.category === "My parts");
                  if (lib) addLibraryPart(lib, [x, y]); else addPreset(p, [x, y]);
                }} />
            ) : (
              <View3D key={theme} elements={scene.elements} result={result} selected={selected} showGhosts={prefs.ghostRays} theme={theme} />
            )}
            {error && <div className="error-banner">{error}</div>}
            {running && (
              <div className="busy">
                simulating… {((performance.now() - runStart) / 1000).toFixed(0)} s · <a href="#" onClick={(e) => { e.preventDefault(); stopRun(); }}>stop</a>
              </div>
            )}
            {notice && !running && <div className="busy">{notice}</div>}
            {toast && (
              <div className="toast"><span className="toast-text" title={toast}>{toast}</span> <button className="mini" onClick={() => { undo(); setToast(null); }}>Undo</button><button className="mini" onClick={() => setToast(null)}>✕</button></div>
            )}
          </div>
          <div className="splitter" title="Drag to resize · double-click to hide or show the results"
            onDoubleClick={() => setResultsOpen((v) => !v)}
            onPointerDown={(ev) => {
              const y0 = ev.clientY, h0 = resultsOpen ? resultsH : 0;
              (ev.target as HTMLElement).setPointerCapture(ev.pointerId);
              const mv = (e: PointerEvent) => { const h = Math.max(0, Math.min(window.innerHeight - 200, h0 - (e.clientY - y0))); setResultsOpen(h > 40); if (h > 40) setResultsH(h); };
              const up = () => { window.removeEventListener("pointermove", mv); window.removeEventListener("pointerup", up); try { localStorage.setItem("optic-sim-results-h", String(resultsH)); } catch { /* ignore */ } };
              window.addEventListener("pointermove", mv);
              window.addEventListener("pointerup", up);
            }}>
            <button className="mini" onClick={() => setResultsOpen((v) => !v)}>{resultsOpen ? "▾ results" : "▴ results"}</button>
          </div>
          {resultsOpen && <div style={{ height: resultsH, minHeight: 0, display: "flex" }}><Results result={result} elements={scene.elements} selected={selected} onSelect={setSelected} onLocate={locate} /></div>}
        </section>
        <aside className="side">
          {designOpen ? (
            <Design scene={scene} result={result} selected={selEl} onApply={(s) => commit(s)} />
          ) : selEl ? (
            <Inspector key={selEl.id} el={selEl} cat={cat} onChange={(p) => updateEl(selEl.id, p)} onDelete={removeSel} onDuplicate={duplicate}
              result={result} elements={scene.elements} error={errorId === selEl.id ? error : null} />
          ) : (
            <div className="pad muted">
              <p>Select an element to edit it, or add one from the left (click, or drag onto the table).</p>
              <p><b>Table:</b> drag to move (snaps to 12.5 mm; hold Shift for 1 mm; near a beam it snaps onto it and aligns, Alt for free placement), blue handle rotates (7.5° snap), wheel zooms, drag empty space to pan. Hover an element for its focal length, beam size and power; click again to reach an element underneath.</p>
              <p><b>Keys:</b> R / Shift+R rotate ±15° (Alt: 1°), arrows nudge 1 mm (Shift: 10), Del removes, Ctrl+D duplicates, Ctrl+Z / Y undo / redo, F zooms to fit.</p>
              <p><b>Conventions:</b> table X/Y, Z up, mm. Each element's dashed arrow is its local +z axis; light is expected to arrive travelling along it. Mirrors reflect light arriving that way.</p>
            </div>
          )}
        </aside>
      </main>
    </div>
  );
}
