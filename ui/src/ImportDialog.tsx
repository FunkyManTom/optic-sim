// Import Thorlabs-style part bundles: .zip (Zemax, STEP, drawings), .zmx, .step/.stp,
// .xlsx/.csv measured transmission (material "compound" data).
import { useEffect, useMemo, useState } from "react";
import type { ElementKindData, MaterialInfo, MeshSpec, StackSurface, Thermal } from "./types";
import { api, fromJson } from "./api";
import { decodeText, expandFiles, extractTransmission, readDelimited, readStep, readXlsx, register, toLocalMesh, type InFile, type Registration, type Solid, type TransmissionData } from "./importers";
import { LineChart } from "./charts";
import { Num } from "./Inspector";
import { fmt } from "./geom";

interface ZmxResult {
  name: string;
  part_number: string;
  kind: { kind: "assembly"; part_number: string; description: string; surfaces: StackSurface[]; meshes: MeshSpec[]; notes: string[] };
  missing_materials: string[];
  design_wavelengths_nm: number[];
  primary_wavelength_nm: number | null;
  notes: string[];
}

interface TransResult { material: Record<string, unknown> & { name: string; thermal?: Thermal | null }; rows: [number, number, number, number][]; notes: string[] }

export interface ImportOutcome {
  label: string;
  hint: string;
  data: ElementKindData | null;
  materials: unknown[];
  saveToLibrary: boolean;
}

type Role = "absorber" | "display" | "ignore";

/** Reverse the optical axis about the middle of the matched lens body (or of the stack). */
function flipReg(reg: Registration, solids: Solid[], surfaces: StackSurface[]): Registration {
  const sign = (reg.sign * -1) as 1 | -1;
  let zmid = 0;
  if (reg.lenses.length) {
    const s = solids[reg.lenses[0]];
    const za = reg.sign * (s.bbox[0][reg.axis] - reg.a0), zb = reg.sign * (s.bbox[1][reg.axis] - reg.a0);
    zmid = (za + zb) / 2;
  } else if (surfaces.length) {
    zmid = (surfaces[0].z_mm + surfaces[surfaces.length - 1].z_mm) / 2;
  }
  // keep the CAD point that maps to zmid fixed: a_mid = a0 + sign·zmid
  const aMid = reg.a0 + reg.sign * zmid;
  return { ...reg, sign, a0: aMid - sign * zmid };
}

export default function ImportDialog({ optical, sceneMaterials, onClose, onDone }: { optical: MaterialInfo[]; sceneMaterials: unknown[]; onClose: () => void; onDone: (o: ImportOutcome) => void }) {
  const [files, setFiles] = useState<InFile[]>([]);
  const [busy, setBusy] = useState("");
  const [errors, setErrors] = useState<string[]>([]);
  const [info, setInfo] = useState<string[]>([]);
  const [zmx, setZmx] = useState<ZmxResult | null>(null);
  const [glassMap, setGlassMap] = useState<Record<string, string>>({});
  const [solids, setSolids] = useState<Solid[]>([]);
  const [roles, setRoles] = useState<Role[]>([]);
  const [names, setNames] = useState<string[]>([]);
  const [reg, setReg] = useState<Registration | null>(null);
  const [zOffset, setZOffset] = useState(0);
  const [trans, setTrans] = useState<TransmissionData | null>(null);
  const [transMat, setTransMat] = useState("");
  const [transThick, setTransThick] = useState(10);
  const [transRes, setTransRes] = useState<TransResult | null>(null);
  const [thermal, setThermal] = useState<Thermal | null>(null);
  const [label, setLabel] = useState("");
  const [save, setSave] = useState(true);
  const [drag, setDrag] = useState(false);

  const [agf, setAgf] = useState<{ name: string }[]>([]);
  const glassNames = useMemo(() => [...optical.filter((m) => !["ambient", "metal", "film"].includes(m.category)).map((m) => m.name), ...(sceneMaterials as { name: string }[]).map((m) => m.name), ...agf.map((m) => m.name)].filter((v, i, a) => a.indexOf(v) === i), [optical, sceneMaterials, agf]);

  const ingest = async (list: InFile[]) => {
    setErrors([]);
    const errs: string[] = [], notes: string[] = [];
    let all: InFile[] = [];
    try { all = expandFiles(list); } catch (e) { errs.push(`unzip: ${e}`); }
    setFiles(all);
    let zmxRes: ZmxResult | null = null;
    // glass catalogues first, so prescriptions can resolve their glasses against them
    all.sort((a, c) => Number(!/\.agf$/i.test(a.name)) - Number(!/\.agf$/i.test(c.name)));
    let agfMats: { name: string }[] = [...agf];
    for (const f of all) {
      const ext = f.name.toLowerCase().split(".").pop() ?? "";
      try {
        if (ext === "agf") {
          const resp = await fetch("/api/import/agf", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ text: decodeText(f.bytes), name: f.name }) });
          if (!resp.ok) throw new Error(await resp.text());
          const r = (await resp.json()) as { materials: { name: string }[]; skipped: string[] };
          agfMats = [...agfMats.filter((m) => !r.materials.some((x) => x.name === m.name)), ...r.materials];
          setAgf(agfMats);
          notes.push(`${f.name}: ${r.materials.length} glasses imported${r.skipped.length ? `, ${r.skipped.length} skipped (${r.skipped.slice(0, 5).join("; ")}${r.skipped.length > 5 ? "…" : ""})` : ""}`);
        } else if (ext === "zmx") {
          setBusy("Reading Zemax prescription…");
          const resp = await fetch("/api/import/zmx", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ text: decodeText(f.bytes), materials: [...sceneMaterials, ...agfMats] }) });
          if (!resp.ok) throw new Error(await resp.text());
          const z: ZmxResult = fromJson<ZmxResult>(await resp.text());
          zmxRes = z;
          setZmx(z);
          setLabel(z.part_number || z.name);
          // never guess: a missing glass must be mapped explicitly (or provided via an .agf catalogue)
          setGlassMap(Object.fromEntries(z.missing_materials.map((g) => [g, ""])));
        } else if (ext === "step" || ext === "stp") {
          setBusy("Tessellating STEP model (OpenCascade)…");
          const s = await readStep(f.bytes);
          setSolids(s);
          setNames(s.map((x, i) => x.name || `Solid ${i + 1}`));
          setRoles(s.map(() => "absorber"));
          if (!label) setLabel(f.name.replace(/[-_]?step\.(step|stp)$/i, "").replace(/\.(step|stp)$/i, ""));
        } else if (ext === "xlsx" || ext === "csv" || ext === "txt" || ext === "tsv") {
          const grid = ext === "xlsx" ? readXlsx(f.bytes) : readDelimited(decodeText(f.bytes));
          const t = extractTransmission(grid, optical.map((m) => m.name));
          setTrans(t);
          setTransMat(t.material ?? "N-BK7");
          if (t.thickness_mm) setTransThick(t.thickness_mm);
          notes.push(`${f.name}: ${t.wl_nm.length} transmission points (${fmt(Math.min(...t.wl_nm), 4)}–${fmt(Math.max(...t.wl_nm), 4)} nm)${t.material ? `, material ${t.material}` : ""}${t.thickness_mm ? `, ${t.thickness_mm} mm sample` : ""}`);
          notes.push(...t.notes.map((n) => `${f.name}: ${n}`));
        } else if (ext === "pdf" || ext === "dxf") {
          notes.push(`${f.name}: drawing noted (not parsed; the prescription and STEP model carry the geometry)`);
        } else if (["png", "jpg", "jpeg", "webp"].includes(ext)) {
          notes.push(`${f.name}: images (e.g. specification tables) cannot be read automatically — enter the values under "Material properties" below`);
          setThermal((t) => t ?? { density: 2510, heat_capacity: 858, conductivity: 1.114, emissivity: 0.9, max_temp_c: 550 });
        } else if (ext === "zmf") {
          notes.push(`${f.name}: Zemax lens catalogue (proprietary binary) — not supported; import individual .zmx prescriptions`);
        } else if (ext === "dat" && /coating/i.test(f.name)) {
          notes.push(`${f.name}: Zemax coating file noted — the Thorlabs coatings in it are encrypted (.ZEC) and cannot be used; set coatings in the inspector`);
        } else if (ext === "zar" || ext === "sldprt" || ext === "html") {
          notes.push(`${f.name}: proprietary format, skipped (use the .zmx / .step files)`);
        } else notes.push(`${f.name}: unrecognised file type, skipped`);
      } catch (e) {
        errs.push(`${f.name}: ${String(e).replace(/^Error: /, "")}`);
      }
    }
    setBusy("");
    setErrors(errs);
    setInfo(notes);
  };

  // registration recomputed when inputs change
  const surfaces = useMemo(() => (zmx ? zmx.kind.surfaces.map((s) => ({ ...s, material_after: s.material_after && glassMap[s.material_after] ? glassMap[s.material_after] : s.material_after })) : []), [zmx, glassMap]);
  useEffect(() => {
    if (!solids.length) return;
    const r = register(solids, surfaces);
    setReg(r);
    setZOffset(0);
    setRoles(solids.map((_, i) => (r.lenses.includes(i) ? "display" : "absorber")));
    setNames(solids.map((s, i) => (r.lenses.includes(i) ? `${zmx?.part_number || "lens"} body (CAD)` : s.name && !s.name.startsWith("Solid") ? s.name : `mount part ${i + 1}`)));
  }, [solids, surfaces]);

  const runTrans = async () => {
    if (!trans) return;
    try {
      const r = await fetch("/api/import/transmission", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ material: transMat, thickness_mm: transThick, wl_nm: trans.wl_nm, t: trans.t, source: trans.title, materials: sceneMaterials }) });
      if (!r.ok) throw new Error(await r.text());
      setTransRes((await r.json()) as TransResult);
    } catch (e) { setErrors((x) => [...x, String(e)]); }
  };

  const finish = async () => {
    let data: ElementKindData | null = null;
    if (zmx || solids.length) {
      const r = reg ? { ...reg, a0: reg.a0 - reg.sign * zOffset } : null;
      const meshes: MeshSpec[] = r ? solids.flatMap((s, i) => (roles[i] === "ignore" ? [] : [toLocalMesh(s, r, names[i], roles[i] as "absorber" | "display", roles[i] === "absorber" ? "anodised aluminium (treated as perfect absorber)" : "")])) : [];
      data = {
        kind: "assembly",
        part_number: zmx?.part_number ?? label,
        description: zmx?.kind.description ?? label,
        surfaces,
        meshes,
        notes: [...(zmx?.kind.notes ?? []), ...(reg?.note ? [reg.note] : [])],
      };
    }
    const materials: unknown[] = [];
    // glasses from imported .agf catalogues that this part uses
    const used = new Set(surfaces.map((x) => x.material_after).filter(Boolean));
    for (const m of agf) if (used.has(m.name)) materials.push(m);
    if (transRes) {
      const m = { ...transRes.material };
      if (thermal) m.thermal = thermal;
      materials.push(m);
    } else if (thermal) {
      // thermal data only: attach to the full definition of the base glass
      const base = transMat || surfaces.find((s) => s.material_after)?.material_after;
      if (base) {
        try {
          const r = await fetch("/api/material_full", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ name: base, materials: sceneMaterials }) });
          if (!r.ok) throw new Error(await r.text());
          materials.push({ ...(await r.json()), thermal });
        } catch (e) { setErrors((x) => [...x, `material properties: ${e}`]); return; }
      }
    }
    if (!zmx && !solids.length) for (const m of agf) if (!materials.includes(m)) materials.push(m);
    const glasses = [...new Set(surfaces.map((s) => s.material_after).filter(Boolean))].join(", ");
    onDone({
      label: label || "Imported part",
      hint: [zmx?.name, glasses, solids.length ? `${solids.length} CAD solids` : ""].filter(Boolean).join(" · "),
      data,
      materials,
      saveToLibrary: save && !!data,
    });
  };

  const onFiles = async (fl: FileList | null) => {
    if (!fl) return;
    const list: InFile[] = await Promise.all(Array.from(fl).map(async (f) => ({ name: f.name, bytes: new Uint8Array(await f.arrayBuffer()) })));
    ingest(list);
  };

  const unmapped = zmx ? zmx.missing_materials.filter((g) => !glassMap[g]) : [];
  const canAdd = (zmx || solids.length || transRes || thermal || agf.length) && !busy && unmapped.length === 0;
  return (
    <div className="modal-bg" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <b>Import part / material data</b>
          <button className="mini" onClick={onClose}>✕</button>
        </div>
        <label className={`drop ${drag ? "over" : ""}`} onDragOver={(e) => { e.preventDefault(); setDrag(true); }} onDragLeave={() => setDrag(false)}
          onDrop={(e) => { e.preventDefault(); setDrag(false); onFiles(e.dataTransfer.files); }}>
          <input type="file" multiple hidden onChange={(e) => onFiles(e.target.files)} />
          <div>Drop files here or click to choose</div>
          <small className="muted">Thorlabs document .zip, Zemax .zmx, Zemax glass catalogue .agf, STEP .step/.stp, measured transmission .xlsx/.csv, spec images</small>
        </label>
        {busy && <div className="muted">{busy}</div>}
        {errors.map((e, i) => <div key={i} className="error small">✗ {e}</div>)}
        {files.length > 0 && <div className="muted small">Files: {files.map((f) => f.name).join(", ")}</div>}
        {info.map((n, i) => <div key={i} className="muted small">• {n}</div>)}

        {zmx && (
          <fieldset className="group">
            <legend>Optical prescription — {zmx.name}</legend>
            <table className="tbl">
              <thead><tr><th>#</th><th>z (mm)</th><th>R (mm)</th><th>k</th><th>semi-Ø</th><th>material after</th></tr></thead>
              <tbody>
                {surfaces.map((s, i) => (
                  <tr key={i}><td>{i + 1}{s.comment ? ` ${s.comment}` : ""}</td><td>{fmt(s.z_mm, 5)}</td><td>{Math.abs(s.radius_mm) > 1e12 ? "∞" : fmt(s.radius_mm, 6)}</td><td>{fmt(s.conic, 3)}</td><td>{fmt(s.semi_diameter_mm, 4)}</td><td>{s.mirror ? "MIRROR" : s.material_after ?? "air"}</td></tr>
                ))}
              </tbody>
            </table>
            {zmx.primary_wavelength_nm && <div className="muted small">Design wavelengths: {zmx.design_wavelengths_nm.map((w) => fmt(w, 4)).join(", ")} nm (primary {fmt(zmx.primary_wavelength_nm, 4)} nm)</div>}
            {zmx.missing_materials.map((g) => (
              <label className="field" key={g}>
                <span className={glassMap[g] ? "" : "error"}>Glass “{g}” is not in the catalogue → use</span>
                <select value={glassMap[g]} onChange={(e) => setGlassMap({ ...glassMap, [g]: e.target.value })}>
                  <option value="">— choose (or drop an .agf glass catalogue) —</option>
                  {glassNames.map((n) => <option key={n}>{n}</option>)}
                </select>
                <em />
              </label>
            ))}
            {zmx.notes.map((n, i) => <div key={i} className="warn small">{n}</div>)}
          </fieldset>
        )}

        {solids.length > 0 && (
          <fieldset className="group">
            <legend>3D model (STEP)</legend>
            {reg && <div className={reg.lenses.length === 0 || !reg.ok ? "warn small" : "muted small"}>{reg.note}</div>}
            <table className="tbl">
              <thead><tr><th>Solid</th><th>Triangles</th><th>Size (mm)</th><th>Role</th></tr></thead>
              <tbody>
                {solids.map((s, i) => (
                  <tr key={i}>
                    <td><input value={names[i]} onChange={(e) => setNames(names.map((n, j) => (j === i ? e.target.value : n)))} /></td>
                    <td>{(s.indices.length / 3).toLocaleString()}</td>
                    <td>{[0, 1, 2].map((k) => fmt(s.bbox[1][k] - s.bbox[0][k], 3)).join(" × ")}</td>
                    <td>
                      <select value={roles[i]} onChange={(e) => setRoles(roles.map((r, j) => (j === i ? (e.target.value as Role) : r)))}>
                        <option value="absorber">mount (absorbs light)</option>
                        <option value="display">display only</option>
                        <option value="ignore">ignore</option>
                      </select>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            <div className="row3">
              <Num label="Axial offset" unit="mm" value={zOffset} onChange={setZOffset} title="Shift the CAD model along the optical axis relative to the prescription" />
              <button className="mini" onClick={() => reg && setReg(flipReg(reg, solids, surfaces))}>Flip axis</button>
              <span className="muted small">axis: STEP {"XYZ"[reg?.axis ?? 2]}</span>
            </div>
            <div className="muted small">The optical surfaces come from the exact prescription; the matched lens body is shown for reference only. Mount parts become perfectly absorbing obstructions in both ray and wave simulations (tessellated CAD, chord error ≈ tessellation tolerance).</div>
          </fieldset>
        )}

        {trans && (
          <fieldset className="group">
            <legend>Measured transmission → bulk absorption</legend>
            <div className="muted small">{trans.title}</div>
            <div className="row3">
              <label className="field"><span>Material</span><select value={transMat} onChange={(e) => { setTransMat(e.target.value); setTransRes(null); }}>{glassNames.map((n) => <option key={n}>{n}</option>)}</select><em /></label>
              <Num label="Sample thickness" unit="mm" value={transThick} onChange={(v) => { setTransThick(v); setTransRes(null); }} />
              <button className="mini" onClick={runTrans}>Derive τᵢ</button>
            </div>
            {transRes && (
              <>
                <LineChart height={150} yMin={0} yMax={1} xLabel="λ (nm)" yLabel="fraction" series={[
                  { name: "measured T (with Fresnel)", x: transRes.rows.map((r) => r[0]), y: transRes.rows.map((r) => r[1]), color: "#58a6ff" },
                  { name: `internal τᵢ (${transThick} mm)`, x: transRes.rows.map((r) => r[0]), y: transRes.rows.map((r) => r[3]), color: "#3fb950" },
                ]} />
                {transRes.notes.map((n, i) => <div key={i} className="muted small">• {n}</div>)}
                <div className="muted small">Inverts T = τ(1−R)²/(1−R²τ²) with R(λ) from the {transMat} dispersion. The scene's “{transMat}” then uses this absorption everywhere.</div>
              </>
            )}
          </fieldset>
        )}

        {thermal && (
          <fieldset className="group">
            <legend>Material properties (from spec table) — {transMat || surfaces.find((s) => s.material_after)?.material_after}</legend>
            <div className="row2">
              <Num label="Density" unit="kg/m³" value={thermal.density} onChange={(v) => setThermal({ ...thermal, density: v })} />
              <Num label="Heat capacity" unit="J/kgK" value={thermal.heat_capacity} onChange={(v) => setThermal({ ...thermal, heat_capacity: v })} />
              <Num label="Conductivity" unit="W/mK" value={thermal.conductivity} onChange={(v) => setThermal({ ...thermal, conductivity: v })} />
              <Num label="Softening / max" unit="°C" value={thermal.max_temp_c ?? 0} onChange={(v) => setThermal({ ...thermal, max_temp_c: v })} />
            </div>
            <div className="muted small">Pre-filled with the N-BK7 values from the Thorlabs specification table (conductivity from the SCHOTT datasheet). Edit if your table differs.</div>
          </fieldset>
        )}

        <div className="modal-foot">
          <label className="field"><span>Part name</span><input value={label} onChange={(e) => setLabel(e.target.value)} /><em /></label>
          <label><input type="checkbox" checked={save} onChange={(e) => setSave(e.target.checked)} /> save to “My parts”</label>
          {unmapped.length > 0 && <span className="error small">map {unmapped.join(", ")} first</span>}
          <button className="primary" disabled={!canAdd} onClick={finish}>{zmx || solids.length ? "Add to setup" : agf.length ? "Add glasses to scene" : "Apply material data"}</button>
        </div>
      </div>
    </div>
  );
}
