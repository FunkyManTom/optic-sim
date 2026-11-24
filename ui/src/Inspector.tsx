// Property editor for the selected element, plus physics helpers.
import { useEffect, useState, type ReactNode } from "react";
import type { Angular, Coating, CoatingInfo, Element, ElementParaxial, SimResult, Lidt, Emission, Emitter, GratingModel, Hole, MaterialInfo, Polarization, Spectrum, StackSurface, ThermalMaterialInfo, TubeSegment } from "./types";
import { api, indexAt } from "./api";
import { LineChart } from "./charts";
import { fmt, toWorld, tubeStations } from "./geom";
import { KIND_LABEL } from "./presets";

export interface Catalog { optical: MaterialInfo[]; thermal: ThermalMaterialInfo[]; coatings?: CoatingInfo[] }

function parseNum(s: string): number | null {
  const t = s.trim().toLowerCase();
  if (["inf", "∞", "infinity", "+inf"].includes(t)) return Infinity;
  if (["-inf", "-∞", "−∞", "-infinity"].includes(t)) return -Infinity;
  const v = Number(t.replace("−", "-"));
  return isFinite(v) ? v : null;
}

export function Num({ label, unit, value, onChange, title, min }: { label: string; unit?: string; value: number; onChange: (v: number) => void; title?: string; min?: number }) {
  const show = (v: number) => (!isFinite(v) || Math.abs(v) >= 1e12 ? (v > 0 ? "inf" : "-inf") : String(Math.round(v * 1e9) / 1e9));
  const [txt, setTxt] = useState(show(value));
  const [focus, setFocus] = useState(false);
  useEffect(() => { if (!focus) setTxt(show(value)); }, [value, focus]);
  const commit = () => {
    const v = parseNum(txt);
    if (v !== null && (min === undefined || v >= min)) onChange(v);
    else setTxt(show(value));
  };
  const bad = parseNum(txt) === null;
  // wheel / ↑↓ while focused: step by one unit of the second significant digit
  // (Shift ×10, Alt ÷10); commits immediately
  const step = (dir: number, ev: { shiftKey: boolean; altKey: boolean }) => {
    const v = parseNum(txt);
    if (v === null || !isFinite(v)) return;
    let st = v === 0 ? 1 : Math.pow(10, Math.floor(Math.log10(Math.abs(v))) - 1);
    if (ev.shiftKey) st *= 10;
    if (ev.altKey) st /= 10;
    const n = Math.round((v + dir * st) / st) * st;
    const nv = Number(n.toPrecision(12));
    if (min !== undefined && nv < min) return;
    setTxt(show(nv));
    onChange(nv);
  };
  return (
    <label className="field" title={title}>
      <span>{label}</span>
      <input className={bad ? "bad" : ""} value={txt} onFocus={() => setFocus(true)} onBlur={() => { setFocus(false); commit(); }}
        onWheel={(e) => { if (focus) { e.preventDefault(); step(e.deltaY < 0 ? 1 : -1, e); } }}
        onChange={(e) => setTxt(e.target.value)} onKeyDown={(e) => {
          if (e.key === "Enter") (e.target as HTMLInputElement).blur();
          else if (e.key === "ArrowUp" || e.key === "ArrowDown") { e.preventDefault(); step(e.key === "ArrowUp" ? 1 : -1, e); }
        }} />
      <em>{unit}</em>
    </label>
  );
}

export function Sel<T extends string>({ label, value, options, onChange }: { label: string; value: T; options: [T, string][]; onChange: (v: T) => void }) {
  return (
    <label className="field">
      <span>{label}</span>
      <select value={value} onChange={(e) => onChange(e.target.value as T)}>
        {options.map(([v, l]) => <option key={v} value={v}>{l}</option>)}
      </select>
      <em />
    </label>
  );
}

function Check({ label, value, onChange }: { label: string; value: boolean; onChange: (v: boolean) => void }) {
  return (
    <label className="field check">
      <span>{label}</span>
      <input type="checkbox" checked={value} onChange={(e) => onChange(e.target.checked)} />
      <em />
    </label>
  );
}

function Text({ label, value, onChange }: { label: string; value: string; onChange: (v: string) => void }) {
  return (
    <label className="field">
      <span>{label}</span>
      <input value={value} onChange={(e) => onChange(e.target.value)} />
      <em />
    </label>
  );
}

function MatSel({ label, value, onChange, cat, filter }: { label: string; value: string; onChange: (v: string) => void; cat: Catalog; filter?: (m: MaterialInfo) => boolean }) {
  const list = cat.optical.filter((m) => (filter ? filter(m) : m.category !== "ambient"));
  const groups = [...new Set(list.map((m) => m.category))];
  const info = cat.optical.find((m) => m.name === value);
  return (
    <>
      <label className="field" title={info ? `${info.source}${info.range_um ? `; valid ${info.range_um[0] * 1000}–${info.range_um[1] * 1000} nm` : ""}` : ""}>
        <span>{label}</span>
        <select value={value} onChange={(e) => onChange(e.target.value)}>
          {!info && <option value={value}>{value} (unknown)</option>}
          {groups.map((g) => (
            <optgroup key={g} label={g}>
              {list.filter((m) => m.category === g).map((m) => <option key={m.name} value={m.name}>{m.name}</option>)}
            </optgroup>
          ))}
        </select>
        <em />
      </label>
    </>
  );
}

function Group({ title, children, extra }: { title: string; children: ReactNode; extra?: ReactNode }) {
  return (
    <fieldset className="group">
      <legend>{title}{extra}</legend>
      {children}
    </fieldset>
  );
}

// ---------------- nested editors ----------------

function SpectrumEditor({ s, onChange }: { s: Spectrum; onChange: (s: Spectrum) => void }) {
  const [prev, setPrev] = useState<{ wl_nm: number[]; power: number[]; coherence_length_mm: number | null } | null>(null);
  useEffect(() => {
    let live = true;
    api.spectrum(s).then((r) => live && setPrev(r)).catch(() => setPrev(null));
    return () => { live = false; };
  }, [JSON.stringify(s)]);
  const kinds: [Spectrum["kind"], string][] = [["monochromatic", "Monochromatic"], ["gaussian", "Gaussian line"], ["lorentzian", "Lorentzian line"], ["blackbody", "Blackbody"], ["lines", "Emission lines"], ["tabulated", "Tabulated"]];
  const change = (k: Spectrum["kind"]) => {
    const c = "center_nm" in s ? s.center_nm : "wl_nm" in s && typeof s.wl_nm === "number" ? s.wl_nm : 550;
    const m: Record<string, Spectrum> = {
      monochromatic: { kind: "monochromatic", wl_nm: c },
      gaussian: { kind: "gaussian", center_nm: c, fwhm_nm: 1 },
      lorentzian: { kind: "lorentzian", center_nm: c, fwhm_nm: 0.001 },
      blackbody: { kind: "blackbody", temp_k: 3000, min_nm: 350, max_nm: 2500 },
      lines: { kind: "lines", lines: [{ wl_nm: c, weight: 1, fwhm_nm: 0 }] },
      tabulated: { kind: "tabulated", wl_nm: [400, 700], power: [1, 1] },
    };
    onChange(m[k]);
  };
  const lc = prev?.coherence_length_mm;
  return (
    <Group title="Emission spectrum">
      <Sel label="Shape" value={s.kind} options={kinds} onChange={change} />
      {s.kind === "monochromatic" && <Num label="λ" unit="nm" value={s.wl_nm} onChange={(v) => onChange({ ...s, wl_nm: v })} />}
      {(s.kind === "gaussian" || s.kind === "lorentzian") && (
        <>
          <Num label="Centre λ" unit="nm" value={s.center_nm} onChange={(v) => onChange({ ...s, center_nm: v })} />
          <Num label="FWHM" unit="nm" value={s.fwhm_nm} min={0} onChange={(v) => onChange({ ...s, fwhm_nm: v })} />
          <Num label="≙ Δν FWHM" unit="GHz" value={(299792.458 * s.fwhm_nm) / (s.center_nm * s.center_nm) * 1e3}
            onChange={(v) => onChange({ ...s, fwhm_nm: (v / 1e3) * s.center_nm * s.center_nm / 299792.458 })} title="Linewidth in frequency (edit either)" />
          <Num label="≙ coherence length" unit="mm" value={lc ?? Infinity}
            title="Mandel definition L = ∫|γ|²; edit to set the linewidth"
            onChange={(v) => {
              const k = s.kind === "gaussian" ? Math.sqrt((2 * Math.LN2) / Math.PI) : 1 / Math.PI;
              onChange({ ...s, fwhm_nm: isFinite(v) && v > 0 ? (k * s.center_nm * s.center_nm) / (v * 1e6) : 0 });
            }} />
        </>
      )}
      {s.kind === "blackbody" && (
        <>
          <Num label="Temperature" unit="K" value={s.temp_k} onChange={(v) => onChange({ ...s, temp_k: v })} />
          <Num label="Band min" unit="nm" value={s.min_nm} onChange={(v) => onChange({ ...s, min_nm: v })} />
          <Num label="Band max" unit="nm" value={s.max_nm} onChange={(v) => onChange({ ...s, max_nm: v })} />
        </>
      )}
      {s.kind === "lines" && (
        <>
          {s.lines.map((l, i) => (
            <div className="row3" key={i}>
              <Num label={`λ${i + 1}`} unit="nm" value={l.wl_nm} onChange={(v) => onChange({ ...s, lines: s.lines.map((q, j) => (j === i ? { ...q, wl_nm: v } : q)) })} />
              <Num label="weight" value={l.weight} onChange={(v) => onChange({ ...s, lines: s.lines.map((q, j) => (j === i ? { ...q, weight: v } : q)) })} />
              <Num label="FWHM" unit="nm" value={l.fwhm_nm} onChange={(v) => onChange({ ...s, lines: s.lines.map((q, j) => (j === i ? { ...q, fwhm_nm: v } : q)) })} />
              <button className="mini" onClick={() => onChange({ ...s, lines: s.lines.filter((_, j) => j !== i) })}>✕</button>
            </div>
          ))}
          <button className="mini" onClick={() => onChange({ ...s, lines: [...s.lines, { wl_nm: 600, weight: 1, fwhm_nm: 0 }] })}>+ line</button>
        </>
      )}
      {s.kind === "tabulated" && (
        <label className="field col">
          <span>λ (nm), relative power per nm — one pair per line</span>
          <textarea rows={5} defaultValue={s.wl_nm.map((w, i) => `${w} ${s.power[i]}`).join("\n")}
            onBlur={(e) => {
              const rows = e.target.value.split("\n").map((l) => l.trim().split(/[\s,;]+/).map(Number)).filter((r) => r.length >= 2 && r.every(isFinite)).sort((a, b) => a[0] - b[0]);
              if (rows.length >= 2) onChange({ kind: "tabulated", wl_nm: rows.map((r) => r[0]), power: rows.map((r) => r[1]) });
            }} />
        </label>
      )}
      {prev && s.kind !== "monochromatic" && (
        <LineChart height={110} series={[{ name: "S(λ)", x: prev.wl_nm, y: prev.power, color: "var(--accent)" }]} xLabel="λ (nm)" yLabel="rel." />
      )}
      <div className="muted small">Coherence length (Mandel): {lc == null ? "∞ (monochromatic)" : `${fmt(lc, 4)} mm`}</div>
    </Group>
  );
}

function PolEditor({ p, onChange }: { p: Polarization; onChange: (p: Polarization) => void }) {
  return (
    <Group title="Polarisation">
      <Sel label="State" value={p.type} options={[["unpolarized", "Unpolarised"], ["linear", "Linear"], ["circular", "Circular"], ["jones", "Jones vector"]]}
        onChange={(t) => onChange(t === "linear" ? { type: "linear", angle_deg: 0 } : t === "circular" ? { type: "circular", right: true } : t === "jones" ? { type: "jones", j: [1, 0, 0, 0] } : { type: "unpolarized" })} />
      {p.type === "linear" && <Num label="Angle from horizontal" unit="°" value={p.angle_deg} onChange={(v) => onChange({ ...p, angle_deg: v })} />}
      {p.type === "circular" && <Check label="Right-handed (clockwise seen by receiver)" value={p.right} onChange={(v) => onChange({ ...p, right: v })} />}
      {p.type === "jones" && (
        <div className="row2">
          {["Re Ex", "Im Ex", "Re Ey", "Im Ey"].map((l, i) => (
            <Num key={l} label={l} value={p.j[i]} onChange={(v) => { const j = [...p.j] as typeof p.j; j[i] = v; onChange({ ...p, j }); }} />
          ))}
        </div>
      )}
    </Group>
  );
}

function CoatingEditor({ title, c, onChange, cat, substrate, aoi }: { title: string; c: Coating; onChange: (c: Coating) => void; cat: Catalog; substrate: string; aoi: number }) {
  const [curve, setCurve] = useState<[number, number, number, number, number][] | null>(null);
  const [range, setRange] = useState<[number, number]>([350, 1200]);
  const [aoiV, setAoi] = useState(aoi);
  const [err, setErr] = useState("");
  const types: [Coating["type"], string][] = [["none", "Uncoated (Fresnel)"], ["quarter_wave_ar", "Single-layer λ/4 AR"], ["stack", "Multilayer stack formula"], ["layers", "Explicit layers"], ["metal", "Metal film"], ["ideal", "Idealised R/A"], ["tabulated", "Measured (vendor data)"]];
  const lib = cat.coatings ?? [];
  const pickLib = async (id: string) => {
    try {
      setErr("");
      const d = await api.coating(id);
      onChange({ type: "tabulated", ...d });
    } catch (e) { setErr(String(e)); }
  };
  const change = (t: Coating["type"]) => {
    if (t === "tabulated") {
      if (lib.length) pickLib(lib[0].id);
      else setErr("The coating library is empty — download the vendor data (dialog on start-up) or check the server's coatings folder.");
      return;
    }
    const m: Record<string, Coating> = {
      none: { type: "none" },
      quarter_wave_ar: { type: "quarter_wave_ar", material: "MgF2 (film)", design_nm: 550 },
      stack: { type: "stack", formula: "(HL)^8 H", design_nm: 1064, high: "Ta2O5 (film)", low: "SiO2 (film)", aoi_deg: 0 },
      layers: { type: "layers", layers: [{ material: "MgF2 (film)", thickness_nm: 100 }] },
      metal: { type: "metal", metal: "Silver", thickness_nm: 150, overcoat: null },
      ideal: { type: "ideal", reflectance: 0.5, absorptance: 0 },
    };
    onChange(m[t]);
  };
  const plot = async () => {
    try {
      setErr("");
      const r = await api.coatingCurve(c, substrate, aoiV, range[0], range[1]);
      setCurve(r.rows);
    } catch (e) { setErr(String(e)); }
  };
  useEffect(() => { if (curve) plot(); }, [JSON.stringify(c), substrate]);
  const film = (m: MaterialInfo) => m.category === "film" || m.category === "glass" || m.category === "crystal" || m.category === "metal";
  return (
    <Group title={title}>
      <Sel label="Type" value={c.type} options={types} onChange={change} />
      {c.type === "quarter_wave_ar" && (
        <>
          <MatSel label="Material" value={c.material} cat={cat} filter={film} onChange={(v) => onChange({ ...c, material: v })} />
          <Num label="Design λ" unit="nm" value={c.design_nm} onChange={(v) => onChange({ ...c, design_nm: v })} />
        </>
      )}
      {c.type === "stack" && (
        <>
          <Text label="Formula" value={c.formula} onChange={(v) => onChange({ ...c, formula: v })} />
          <MatSel label="H" value={c.high} cat={cat} filter={film} onChange={(v) => onChange({ ...c, high: v })} />
          <MatSel label="L" value={c.low} cat={cat} filter={film} onChange={(v) => onChange({ ...c, low: v })} />
          <Num label="Design λ" unit="nm" value={c.design_nm} onChange={(v) => onChange({ ...c, design_nm: v })} />
          <Num label="Design AOI" unit="°" value={c.aoi_deg} onChange={(v) => onChange({ ...c, aoi_deg: v })} />
          <div className="muted small">Quarter-wave optical thicknesses at the design λ/AOI; "2L" = half-wave, groups "(HL)^n". Listed from the air side.</div>
        </>
      )}
      {c.type === "layers" && (
        <>
          {c.layers.map((l, i) => (
            <div className="row3" key={i}>
              <MatSel label={`#${i + 1}`} value={l.material} cat={cat} filter={film} onChange={(v) => onChange({ ...c, layers: c.layers.map((q, j) => (j === i ? { ...q, material: v } : q)) })} />
              <Num label="d" unit="nm" value={l.thickness_nm} onChange={(v) => onChange({ ...c, layers: c.layers.map((q, j) => (j === i ? { ...q, thickness_nm: v } : q)) })} />
              <button className="mini" onClick={() => onChange({ ...c, layers: c.layers.filter((_, j) => j !== i) })}>✕</button>
            </div>
          ))}
          <button className="mini" onClick={() => onChange({ ...c, layers: [...c.layers, { material: "SiO2 (film)", thickness_nm: 100 }] })}>+ layer</button>
          <div className="muted small">Listed from the air side toward the substrate.</div>
        </>
      )}
      {c.type === "metal" && (
        <>
          <MatSel label="Metal" value={c.metal} cat={cat} filter={(m) => m.category === "metal"} onChange={(v) => onChange({ ...c, metal: v })} />
          <Num label="Thickness" unit="nm" value={c.thickness_nm} onChange={(v) => onChange({ ...c, thickness_nm: v })} />
          <Check label="Protective overcoat" value={!!c.overcoat} onChange={(v) => onChange({ ...c, overcoat: v ? { material: "SiO2 (film)", thickness_nm: 100 } : null })} />
          {c.overcoat && (
            <>
              <MatSel label="Overcoat" value={c.overcoat.material} cat={cat} filter={film} onChange={(v) => onChange({ ...c, overcoat: { ...c.overcoat!, material: v } })} />
              <Num label="Overcoat d" unit="nm" value={c.overcoat.thickness_nm} onChange={(v) => onChange({ ...c, overcoat: { ...c.overcoat!, thickness_nm: v } })} />
            </>
          )}
        </>
      )}
      {c.type === "tabulated" && (() => {
        const info = lib.find((l) => l.label === c.name);
        const origin = (q: 0 | 1) => (c.n_eff ? "set here" : info ? info.n_eff_origin[q] : "?");
        return (
          <>
            <Sel label="Coating" value={info?.id ?? "__scene"} options={[...(info ? [] : [["__scene", `${c.name} (embedded in scene)`] as [string, string]]), ...lib.map((l) => [l.id, l.label] as [string, string])]}
              onChange={(id) => id !== "__scene" && pickLib(id)} />
            <div className="muted small">
              {c.kind === "metal" ? "Metal film: opaque, A = 1 − R." : "Dielectric: T = 1 − R unless measured."} Measured at {[...new Set(c.curves.map((k) => k.aoi_deg))].sort((a, b) => a - b).map((a) => `${a}°`).join(", ")}
              {info ? `, ${fmt(info.wl_range_nm[0], 4)}–${fmt(info.wl_range_nm[1], 4)} nm` : ""}. Source: {c.source || "–"}
            </div>
            {c.kind === "metal" ? (
              <div className="muted small">Angles between the measured ones are interpolated; beyond them the curve is scaled by the Fresnel ratio of bulk {c.fresnel_metal ?? "metal"} (overcoat neglected).</div>
            ) : (
              <>
                <Check label="Set n_eff (angle shift)" value={!!c.n_eff} onChange={(on) => onChange({ ...c, n_eff: on ? (info?.n_eff ?? [1.7, 1.7]) : null })} />
                {c.n_eff ? (
                  <div className="row2">
                    <Num label="n_eff s" value={c.n_eff[0]} min={1} onChange={(v) => onChange({ ...c, n_eff: [v, c.n_eff![1]] })} />
                    <Num label="n_eff p" value={c.n_eff[1]} min={1} onChange={(v) => onChange({ ...c, n_eff: [c.n_eff![0], v] })} />
                  </div>
                ) : (
                  <div className="muted small">
                    n_eff {info ? `${fmt(info.n_eff[0], 3)} (s, ${origin(0)}) / ${fmt(info.n_eff[1], 3)} (p, ${origin(1)})` : "fitted from two angles where possible, else 1.7 (assumed)"}
                    {info?.n_eff_note.filter(Boolean).map((n, i) => <div key={i}>fit rejected ({i === 0 ? "s" : "p"}): {n}</div>)}
                  </div>
                )}
                <div className="muted small">Other angles: blue shift λ(θ) = λ₀√(1 − sin²θ/n_eff²), interpolated between measured angles. A warning is raised when a beam meets the coating &gt; 5° outside the measured range.</div>
              </>
            )}
          </>
        );
      })()}
      {c.type === "ideal" && (
        <>
          <Num label="Reflectance R" value={c.reflectance} min={0} onChange={(v) => onChange({ ...c, reflectance: Math.min(1, v) })} />
          <Num label="Absorptance A" value={c.absorptance} min={0} onChange={(v) => onChange({ ...c, absorptance: Math.min(1, v) })} />
          <div className="muted small">Idealised: wavelength-, angle- and polarisation-independent (T = 1 − R − A).</div>
        </>
      )}
      <div className="row3">
        <Num label="Plot from" unit="nm" value={range[0]} onChange={(v) => setRange([v, range[1]])} />
        <Num label="to" unit="nm" value={range[1]} onChange={(v) => setRange([range[0], v])} />
        <Num label="AOI" unit="°" value={aoiV} onChange={setAoi} />
      </div>
      <button className="mini" onClick={plot}>Plot R / T on {substrate}</button>
      {err && <div className="error small">{err}</div>}
      {curve && (
        <LineChart height={150} yMin={0} yMax={1} xLabel="λ (nm)" yLabel="R, T" series={[
          { name: "Rs", x: curve.map((r) => r[0]), y: curve.map((r) => r[1]), color: "#f78166" },
          { name: "Rp", x: curve.map((r) => r[0]), y: curve.map((r) => r[2]), color: "#ffa657", dashed: true },
          { name: "Ts", x: curve.map((r) => r[0]), y: curve.map((r) => r[3]), color: "#58a6ff" },
          { name: "Tp", x: curve.map((r) => r[0]), y: curve.map((r) => r[4]), color: "#79c0ff", dashed: true },
        ]} />
      )}
    </Group>
  );
}

function EmitterEditor({ e, onChange }: { e: Emitter; onChange: (e: Emitter) => void }) {
  return (
    <Group title="Emitter geometry (initial profile)">
      <Sel label="Shape" value={e.type} options={[["point", "Point"], ["disk", "Disk (uniform)"], ["rect", "Rectangle (uniform)"], ["gaussian", "Gaussian profile"], ["sphere", "Sphere (bulb)"]]}
        onChange={(t) => onChange(t === "disk" ? { type: "disk", radius_mm: 1 } : t === "rect" ? { type: "rect", width_mm: 1, height_mm: 1 } : t === "gaussian" ? { type: "gaussian", w_mm: 1 } : t === "sphere" ? { type: "sphere", radius_mm: 1 } : { type: "point" })} />
      {(e.type === "disk" || e.type === "sphere") && <Num label="Radius" unit="mm" value={e.radius_mm} onChange={(v) => onChange({ ...e, radius_mm: v })} />}
      {e.type === "rect" && (
        <div className="row2">
          <Num label="Width" unit="mm" value={e.width_mm} onChange={(v) => onChange({ ...e, width_mm: v })} />
          <Num label="Height" unit="mm" value={e.height_mm} onChange={(v) => onChange({ ...e, height_mm: v })} />
        </div>
      )}
      {e.type === "gaussian" && <Num label="1/e² radius" unit="mm" value={e.w_mm} onChange={(v) => onChange({ ...e, w_mm: v })} />}
    </Group>
  );
}

function AngularEditor({ a, onChange }: { a: Angular; onChange: (a: Angular) => void }) {
  return (
    <Group title="Angular distribution (divergence)">
      <Sel label="Law" value={a.type} options={[["lambertian", "Lambertian"], ["uniform_cone", "Uniform cone"], ["gaussian", "Gaussian"], ["isotropic", "Isotropic (4π)"], ["collimated", "Collimated"]]}
        onChange={(t) => onChange(t === "lambertian" ? { type: "lambertian", max_half_angle_deg: 90 } : t === "uniform_cone" ? { type: "uniform_cone", half_angle_deg: 10 } : t === "gaussian" ? { type: "gaussian", half_angle_deg: 1 } : t === "isotropic" ? { type: "isotropic" } : { type: "collimated" })} />
      {a.type === "lambertian" && <Num label="Truncation half-angle" unit="°" value={a.max_half_angle_deg} onChange={(v) => onChange({ ...a, max_half_angle_deg: v })} />}
      {a.type === "uniform_cone" && <Num label="Half-angle" unit="°" value={a.half_angle_deg} onChange={(v) => onChange({ ...a, half_angle_deg: v })} />}
      {a.type === "gaussian" && <Num label="1/e² half-angle" unit="°" value={a.half_angle_deg} onChange={(v) => onChange({ ...a, half_angle_deg: v })} />}
      <div className="muted small">Power is the radiant flux emitted into this distribution.</div>
    </Group>
  );
}

function GratingEditor({ m, onChange }: { m: GratingModel; onChange: (m: GratingModel) => void }) {
  return (
    <Group title="Diffraction efficiency model">
      <Sel label="Model" value={m.type} options={[["blazed", "Blazed (scalar)"], ["sinusoidal", "Sinusoidal (scalar)"], ["table", "Fixed table"]]}
        onChange={(t) => onChange(t === "blazed" ? { type: "blazed", blaze_nm: 500, max_order: 3 } : t === "sinusoidal" ? { type: "sinusoidal", depth_nm: 300, max_order: 4 } : { type: "table", orders: [[0, 0.1], [1, 0.8]] })} />
      {m.type === "blazed" && (
        <>
          <Num label="Blaze λ (1st order)" unit="nm" value={m.blaze_nm} onChange={(v) => onChange({ ...m, blaze_nm: v })} />
          <Num label="Max |order|" value={m.max_order} onChange={(v) => onChange({ ...m, max_order: Math.round(v) })} />
        </>
      )}
      {m.type === "sinusoidal" && (
        <>
          <Num label="Groove depth (p-p)" unit="nm" value={m.depth_nm} onChange={(v) => onChange({ ...m, depth_nm: v })} />
          <Num label="Max |order|" value={m.max_order} onChange={(v) => onChange({ ...m, max_order: Math.round(v) })} />
        </>
      )}
      {m.type === "table" && (
        <label className="field col">
          <span>order efficiency — one per line (absolute)</span>
          <textarea rows={4} defaultValue={m.orders.map((o) => `${o[0]} ${o[1]}`).join("\n")}
            onBlur={(e) => onChange({ type: "table", orders: e.target.value.split("\n").map((l) => l.trim().split(/[\s,;]+/).map(Number)).filter((r) => r.length >= 2 && r.every(isFinite)).map((r) => [Math.round(r[0]), r[1]] as [number, number]) })} />
        </label>
      )}
      <div className="muted small">Scalar (thin-grating) theory: accurate for period ≫ λ; polarisation-independent. Efficiencies are renormalised over propagating orders.</div>
    </Group>
  );
}

// ---------------- helpers ----------------

function LensHelper({ e, set, f0, wl0 }: { e: Extract<Element, { kind: "lens" }>; set: (p: Partial<Element>) => void; f0?: number; wl0?: number }) {
  const [f, setF] = useState(f0 != null ? Math.round(f0 * 1e3) / 1e3 : 100);
  const [wl, setWl] = useState(wl0 != null ? Math.round(wl0 * 1e3) / 1e3 : 587.6);
  const [shape, setShape] = useState<"plano" | "bi">("plano");
  const [info, setInfo] = useState("");
  const apply = async () => {
    const { n } = await indexAt(e.material, wl);
    // thick-lens: plano-convex f = R/(n−1) exactly (back surface flat);
    // equi-biconvex: 1/f = (n−1)(2/R − (n−1)t/(nR²)) → solve the quadratic for R
    let r1: number, r2: number;
    if (shape === "plano") { r1 = f * (n - 1); r2 = Infinity; }
    else {
      const t = e.center_thickness_mm;
      const a = 1 / f, b = -2 * (n - 1), c = ((n - 1) ** 2 * t) / n;
      const R = (-b + Math.sqrt(b * b - 4 * a * c)) / (2 * a);
      r1 = R; r2 = -R;
    }
    if (f < 0) { /* negative lens: radii sign handled by formulas */ }
    set({ r1_mm: Math.round(r1 * 1e4) / 1e4, r2_mm: r2 } as Partial<Element>);
    setInfo(`n(${wl} nm) = ${n.toFixed(5)} → R = ${fmt(r1, 5)} mm (paraxial effective focal length)`);
  };
  return (
    <Group title="Design helper">
      <div className="row3">
        <Num label="Focal length" unit="mm" value={f} onChange={setF} />
        <Num label="at λ" unit="nm" value={wl} onChange={setWl} />
        <Sel label="Form" value={shape} options={[["plano", "Plano"], ["bi", "Equi-bi"]]} onChange={setShape} />
      </div>
      <button className="mini" onClick={apply}>Set radii</button>
      {info && <div className="muted small">{info}</div>}
    </Group>
  );
}

function WaveplateHelper({ e, set }: { e: Extract<Element, { kind: "waveplate" }>; set: (p: Partial<Element>) => void }) {
  const [wl, setWl] = useState(632.8);
  const [ret, setRet] = useState(0.25);
  const [info, setInfo] = useState("");
  useEffect(() => {
    indexAt(e.material, wl).then(({ n, ne }) => {
      if (ne == null) { setInfo(`${e.material} is isotropic — choose a birefringent crystal.`); return; }
      const dn = ne - n;
      const waves = (dn * e.thickness_mm * 1e6) / wl;
      setInfo(`Δn(${wl} nm) = ${dn.toExponential(4)} → current retardance ${waves.toFixed(4)} waves`);
    });
  }, [e.material, e.thickness_mm, wl]);
  const apply = async () => {
    const { n, ne } = await indexAt(e.material, wl);
    if (ne == null) return;
    set({ thickness_mm: Math.abs((ret * wl * 1e-6) / (ne - n)) } as Partial<Element>);
  };
  return (
    <Group title="Retardance helper">
      <div className="row2">
        <Num label="Retardance" unit="waves" value={ret} onChange={setRet} />
        <Num label="at λ" unit="nm" value={wl} onChange={setWl} />
      </div>
      <button className="mini" onClick={apply}>Set thickness</button>
      <div className="muted small">{info}</div>
    </Group>
  );
}


// ---------------- safety / crystals ----------------

function LidtEditor({ l, onChange }: { l: Lidt | null | undefined; onChange: (l: Lidt | null) => void }) {
  const v = l ?? {};
  const pulsed = v.pulsed ?? null, cw = v.cw ?? null, bulk = v.bulk ?? null;
  const set = (p: Partial<Lidt>) => {
    const n = { ...v, ...p };
    onChange(n.pulsed || n.cw || n.bulk ? n : null);
  };
  return (
    <Group title="Damage threshold (LIDT)">
      <Check label="Pulsed LIDT" value={!!pulsed} onChange={(on) => set({ pulsed: on ? { fluence_j_cm2: 10, pulse_s: 10e-9, wl_nm: 1064 } : null })} />
      {pulsed && (
        <div className="row3">
          <Num label="Fluence" unit="J/cm²" value={pulsed.fluence_j_cm2} onChange={(x) => set({ pulsed: { ...pulsed, fluence_j_cm2: x } })} />
          <Num label="at pulse" unit="s" value={pulsed.pulse_s} onChange={(x) => set({ pulsed: { ...pulsed, pulse_s: x } })} />
          <Num label="at λ" unit="nm" value={pulsed.wl_nm} onChange={(x) => set({ pulsed: { ...pulsed, wl_nm: x } })} />
        </div>
      )}
      <Check label="CW LIDT" value={!!cw} onChange={(on) => set({ cw: on ? { w_per_cm: 1000, wl_nm: 1064 } : null })} />
      {cw && (
        <div className="row2">
          <Num label="Linear power density" unit="W/cm" value={cw.w_per_cm} onChange={(x) => set({ cw: { ...cw, w_per_cm: x } })} />
          <Num label="at λ" unit="nm" value={cw.wl_nm} onChange={(x) => set({ cw: { ...cw, wl_nm: x } })} />
        </div>
      )}
      <div className="muted small">Datasheet values (Thorlabs convention). Scaled to the beam's pulse length (∝√τ) and wavelength (∝λ) and compared with the peak fluence / power per 1/e² diameter on each surface — see Results → Safety.</div>
      <Check label="Bulk threshold (override)" value={!!bulk} onChange={(on) => set({ bulk: on ? { intensity_w_cm2: 1e11, pulse_s: 8e-9, wl_nm: 1064, slm: false, source: "user" } : null })} />
      {bulk && (
        <>
          <div className="row3">
            <Num label="Peak irradiance" unit="W/cm²" value={bulk.intensity_w_cm2} min={0} onChange={(x) => set({ bulk: { ...bulk, intensity_w_cm2: x } })} />
            <Num label="at pulse" unit="s" value={bulk.pulse_s} onChange={(x) => set({ bulk: { ...bulk, pulse_s: x } })} />
            <Num label="at λ" unit="nm" value={bulk.wl_nm} onChange={(x) => set({ bulk: { ...bulk, wl_nm: x } })} />
          </div>
          <Check label="Measured with a seeded (SLM) laser" value={!!bulk.slm} onChange={(x) => set({ bulk: { ...bulk, slm: x } })} />
        </>
      )}
      <div className="muted small">Bulk (internal) damage: foci inside the glass — of the main beam and of ghosts — are compared by peak irradiance with this value, or else the material's published threshold, for 1–100 ns pulses. A threshold measured with a seeded laser is divided by 4 for unseeded sources (Smith &amp; Do 2008).</div>
    </Group>
  );
}

interface PM { config: string; theta_deg: number; d_eff_pm_v: number | null; phi_opt_deg: number | null; d_eff_opt_pm_v: number | null; walkoff_mrad: number }

function PhaseMatchHelper({ e, set }: { e: Extract<Element, { kind: "nonlinear_crystal" }>; set: (p: Partial<Element>) => void }) {
  const [l1, setL1] = useState(1064);
  const [l2, setL2] = useState(532);
  const [res, setRes] = useState<PM[] | null>(null);
  const [err, setErr] = useState("");
  const sfg = e.process.startsWith("sfg");
  const calc = async () => {
    setErr("");
    try {
      const r = await fetch("/api/phase_match", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ material: e.material, process: e.process, lam1_nm: l1, lam2_nm: l2, phi_deg: e.phi_deg }) });
      if (!r.ok) throw new Error(await r.text());
      setRes(await r.json());
    } catch (x) { setErr(String(x)); setRes(null); }
  };
  return (
    <Group title="Phase matching">
      <div className="row3">
        <Num label={sfg ? "λ₁" : "Fundamental λ"} unit="nm" value={l1} onChange={setL1} />
        {sfg && <Num label="λ₂" unit="nm" value={l2} onChange={setL2} />}
        <span className="field"><span>&nbsp;</span><button className="mini" onClick={calc}>Solve θ</button><em /></span>
      </div>
      {err && <div className="warn small">{err}</div>}
      {res && res.length === 0 && <div className="warn small">No collinear phase matching for this process in {e.material}.</div>}
      {res && res.map((r, i) => (
        <div key={i} className="small pm-row">
          <span>{r.config}: <b>θ = {r.theta_deg.toFixed(2)}°</b>, d_eff {r.d_eff_pm_v == null ? "–" : r.d_eff_pm_v.toFixed(3)} pm/V at φ = {e.phi_deg}°{r.phi_opt_deg != null && (r.d_eff_opt_pm_v ?? 0) > (r.d_eff_pm_v ?? 0) * 1.01 ? ` (max ${r.d_eff_opt_pm_v!.toFixed(3)} at φ = ${r.phi_opt_deg}°)` : ""}, walk-off {r.walkoff_mrad.toFixed(1)} mrad</span>
          <button className="mini" title="Set θ and the d_eff-optimal φ" onClick={() => set({ theta_deg: Math.round(r.theta_deg * 1000) / 1000, ...(r.phi_opt_deg != null ? { phi_deg: r.phi_opt_deg } : {}) } as Partial<Element>)}>use</button>
        </div>
      ))}
      <div className="muted small">o = polarisation ⟂ to the plane of beam and optic axis. With axis azimuth 0° the axis lies in the horizontal plane, so the ordinary wave is vertically polarised.</div>
    </Group>
  );
}

// ---------------- main inspector ----------------

export default function Inspector({ el, cat, onChange, onDelete, onDuplicate, result, elements, error }: { el: Element; cat: Catalog; onChange: (p: Partial<Element>) => void; onDelete: () => void; onDuplicate: () => void; result?: SimResult | null; elements?: Element[]; error?: string | null }) {
  const set = (p: Partial<Element>) => onChange(p);
  const e = el;
  const pos = e.position;
  const par = result?.paraxial?.find((q) => q.id === e.id);
  return (
    <div className="inspector">
      <div className="insp-head">
        <span className="kind">{KIND_LABEL[e.kind]}</span>
        <button className="mini" onClick={onDuplicate} title="Duplicate (Ctrl+D)">Duplicate</button>
        <button className="mini danger" onClick={onDelete} title="Delete (Del)">Delete</button>
      </div>
      {error && <div className="insp-error">⚠ {error.replace(/^.*?\): /, "")}</div>}
      {par && <FocalInfo q={par} />}
      {e.kind === "mirror" && result && <FoldHelper e={e} result={result} elements={elements ?? []} set={set} />}
      <Group title="Placement">
        <Text label="Name" value={e.name} onChange={(v) => set({ name: v })} />
        <Check label="Enabled" value={e.enabled} onChange={(v) => set({ enabled: v })} />
        <div className="row3">
          <Num label="X" unit="mm" value={pos[0]} onChange={(v) => set({ position: [v, pos[1], pos[2]] })} />
          <Num label="Y" unit="mm" value={pos[1]} onChange={(v) => set({ position: [pos[0], v, pos[2]] })} />
          <Num label="Z" unit="mm" value={pos[2]} onChange={(v) => set({ position: [pos[0], pos[1], v] })} />
        </div>
        <div className="row3">
          <Num label="Yaw" unit="°" value={e.yaw} onChange={(v) => set({ yaw: v })} title="Rotation about the vertical; 0 = optical axis along +X" />
          <Num label="Pitch" unit="°" value={e.pitch} onChange={(v) => set({ pitch: v })} title="Tilt of the optical axis out of the table plane" />
          <Num label="Roll" unit="°" value={e.roll} onChange={(v) => set({ roll: v })} title="Rotation about the element's own axis" />
        </div>
      </Group>

      {e.kind === "laser_source" && (
        <>
          <Group title="Beam">
            <Num label="Average power" unit="W" value={e.power_w} onChange={(v) => set({ power_w: v })} />
            <div className="row2">
              <Num label="Waist w₀x (1/e²)" unit="mm" value={e.waist_mm[0]} onChange={(v) => set({ waist_mm: [v, e.waist_mm[1]] })} />
              <Num label="w₀y" unit="mm" value={e.waist_mm[1]} onChange={(v) => set({ waist_mm: [e.waist_mm[0], v] })} />
              <Num label="Waist pos. x" unit="mm" value={e.waist_z_mm[0]} onChange={(v) => set({ waist_z_mm: [v, e.waist_z_mm[1]] })} title="Waist location relative to the aperture (+ = downstream)" />
              <Num label="Waist pos. y" unit="mm" value={e.waist_z_mm[1]} onChange={(v) => set({ waist_z_mm: [e.waist_z_mm[0], v] })} />
              <Num label="M²x" value={e.m2[0]} min={1} onChange={(v) => set({ m2: [v, e.m2[1]] })} />
              <Num label="M²y" value={e.m2[1]} min={1} onChange={(v) => set({ m2: [e.m2[0], v] })} />
            </div>
            <BeamInfo e={e} />
            <Num label="Rays (override)" value={e.rays ?? 0} onChange={(v) => set({ rays: v > 0 ? Math.round(v) : null } as Partial<Element>)} title="0 = use the global setting" />
          </Group>
          <EmissionEditor em={e.emission ?? { type: "cw" }} avg={e.power_w} onChange={(em) => set({ emission: em } as Partial<Element>)} />
          <SpectrumEditor s={e.spectrum} onChange={(s) => set({ spectrum: s })} />
          <PolEditor p={e.polarization} onChange={(p) => set({ polarization: p })} />
        </>
      )}

      {e.kind === "assembly" && <AssemblyEditor e={e} set={set} cat={cat} />}

      {e.kind === "extended_source" && (
        <>
          <Group title="Output">
            <Num label="Radiant flux" unit="W" value={e.power_w} onChange={(v) => set({ power_w: v })} />
            <Num label="Rays (override)" value={e.rays ?? 0} onChange={(v) => set({ rays: v > 0 ? Math.round(v) : null } as Partial<Element>)} />
          </Group>
          <EmitterEditor e={e.emitter} onChange={(v) => set({ emitter: v })} />
          <AngularEditor a={e.angular} onChange={(v) => set({ angular: v })} />
          <SpectrumEditor s={e.spectrum} onChange={(s) => set({ spectrum: s })} />
          <PolEditor p={e.polarization} onChange={(p) => set({ polarization: p })} />
        </>
      )}

      {e.kind === "lens" && (
        <>
          <Group title="Lens">
            <MatSel label="Glass" value={e.material} cat={cat} onChange={(v) => set({ material: v })} />
            <div className="row2">
              <Num label="Diameter" unit="mm" value={e.diameter_mm} onChange={(v) => set({ diameter_mm: v })} />
              <Num label="Centre thickness" unit="mm" value={e.center_thickness_mm} onChange={(v) => set({ center_thickness_mm: v })} />
              <Num label="R₁" unit="mm" value={e.r1_mm} onChange={(v) => set({ r1_mm: v })} title="+ = centre of curvature downstream; inf = flat" />
              <Num label="R₂" unit="mm" value={e.r2_mm} onChange={(v) => set({ r2_mm: v })} />
              <Num label="Conic k₁" value={e.k1} onChange={(v) => set({ k1: v })} />
              <Num label="Conic k₂" value={e.k2} onChange={(v) => set({ k2: v })} />
            </div>
            <Text label="Asphere 1 (A4, A6, …)" value={e.asph1.join(", ")} onChange={(v) => set({ asph1: v.split(/[,\s]+/).filter(Boolean).map(Number).filter(isFinite) })} />
            <Text label="Asphere 2 (A4, A6, …)" value={e.asph2.join(", ")} onChange={(v) => set({ asph2: v.split(/[,\s]+/).filter(Boolean).map(Number).filter(isFinite) })} />
            <Check label="Cylindrical (power in vertical plane)" value={e.cylindrical} onChange={(v) => set({ cylindrical: v })} />
          </Group>
          <LensHelper e={e} set={set} f0={par?.efl_mm[0] ?? par?.efl_mm[1] ?? undefined} wl0={par?.wavelength_nm} />
          <CoatingEditor title="Coating, surface 1" c={e.coating1} onChange={(c) => set({ coating1: c })} cat={cat} substrate={e.material} aoi={0} />
          <CoatingEditor title="Coating, surface 2" c={e.coating2} onChange={(c) => set({ coating2: c })} cat={cat} substrate={e.material} aoi={0} />
        </>
      )}

      {e.kind === "doublet" && (
        <>
          <Group title="Cemented doublet">
            <MatSel label="Glass 1" value={e.material1} cat={cat} onChange={(v) => set({ material1: v })} />
            <MatSel label="Glass 2" value={e.material2} cat={cat} onChange={(v) => set({ material2: v })} />
            <div className="row2">
              <Num label="Diameter" unit="mm" value={e.diameter_mm} onChange={(v) => set({ diameter_mm: v })} />
              <Num label="R₁" unit="mm" value={e.r1_mm} onChange={(v) => set({ r1_mm: v })} />
              <Num label="R₂ (cemented)" unit="mm" value={e.r2_mm} onChange={(v) => set({ r2_mm: v })} />
              <Num label="R₃" unit="mm" value={e.r3_mm} onChange={(v) => set({ r3_mm: v })} />
              <Num label="t₁" unit="mm" value={e.t1_mm} onChange={(v) => set({ t1_mm: v })} />
              <Num label="t₂" unit="mm" value={e.t2_mm} onChange={(v) => set({ t2_mm: v })} />
            </div>
          </Group>
          <CoatingEditor title="Coating, front" c={e.coating1} onChange={(c) => set({ coating1: c })} cat={cat} substrate={e.material1} aoi={0} />
          <CoatingEditor title="Coating, back" c={e.coating3} onChange={(c) => set({ coating3: c })} cat={cat} substrate={e.material2} aoi={0} />
        </>
      )}

      {e.kind === "mirror" && (
        <>
          <Group title="Mirror (reflective face toward −z, see arrow)">
            <MatSel label="Substrate" value={e.substrate} cat={cat} onChange={(v) => set({ substrate: v })} />
            <div className="row2">
              <Num label="Diameter" unit="mm" value={e.diameter_mm} onChange={(v) => set({ diameter_mm: v })} />
              <Num label="Thickness" unit="mm" value={e.thickness_mm} onChange={(v) => set({ thickness_mm: v })} />
              <Num label="Radius (− concave)" unit="mm" value={e.radius_mm} onChange={(v) => set({ radius_mm: v })} />
              <Num label="Conic (−1 parabola)" value={e.conic} onChange={(v) => set({ conic: v })} />
              <Num label="Decentre x" unit="mm" value={e.decenter_mm[0]} onChange={(v) => set({ decenter_mm: [v, e.decenter_mm[1]] })} />
              <Num label="Decentre y" unit="mm" value={e.decenter_mm[1]} onChange={(v) => set({ decenter_mm: [e.decenter_mm[0], v] })} />
            </div>
          </Group>
          <CoatingEditor title="Front coating" c={e.coating} onChange={(c) => set({ coating: c })} cat={cat} substrate={e.substrate} aoi={45} />
          <CoatingEditor title="Back-face coating" c={e.back_coating} onChange={(c) => set({ back_coating: c })} cat={cat} substrate={e.substrate} aoi={0} />
        </>
      )}

      {e.kind === "prism" && (
        <>
          <Group title="Prism">
            <MatSel label="Glass" value={e.material} cat={cat} onChange={(v) => set({ material: v })} />
            <div className="row2">
              <Num label="Apex angle" unit="°" value={e.apex_angle_deg} onChange={(v) => set({ apex_angle_deg: v })} />
              <Num label="Leg length" unit="mm" value={e.leg_mm} onChange={(v) => set({ leg_mm: v })} />
              <Num label="Height" unit="mm" value={e.height_mm} onChange={(v) => set({ height_mm: v })} />
            </div>
          </Group>
          <CoatingEditor title="Face coating" c={e.coating} onChange={(c) => set({ coating: c })} cat={cat} substrate={e.material} aoi={0} />
        </>
      )}

      {e.kind === "beamsplitter_cube" && (
        <>
          <Group title="Cube">
            <MatSel label="Glass" value={e.material} cat={cat} onChange={(v) => set({ material: v })} />
            <Num label="Edge" unit="mm" value={e.size_mm} onChange={(v) => set({ size_mm: v })} />
          </Group>
          <CoatingEditor title="Diagonal coating (glass both sides)" c={e.coating} onChange={(c) => set({ coating: c })} cat={cat} substrate={e.material} aoi={45} />
          <CoatingEditor title="Outer face coating" c={e.face_coating} onChange={(c) => set({ face_coating: c })} cat={cat} substrate={e.material} aoi={0} />
        </>
      )}

      {e.kind === "grating" && (
        <>
          <Group title="Grating (grooves vertical)">
            <div className="row2">
              <Num label="Width" unit="mm" value={e.width_mm} onChange={(v) => set({ width_mm: v })} />
              <Num label="Height" unit="mm" value={e.height_mm} onChange={(v) => set({ height_mm: v })} />
              <Num label="Groove density" unit="l/mm" value={e.lines_per_mm} onChange={(v) => set({ lines_per_mm: v })} />
              <Num label="Efficiency scale" value={e.efficiency_scale} onChange={(v) => set({ efficiency_scale: v })} title="e.g. coating reflectance" />
            </div>
            <Check label="Reflective" value={e.reflective} onChange={(v) => set({ reflective: v })} />
          </Group>
          <GratingEditor m={e.model} onChange={(m) => set({ model: m })} />
        </>
      )}

      {e.kind === "waveplate" && (
        <>
          <Group title="Waveplate (uniaxial)">
            <MatSel label="Crystal" value={e.material} cat={cat} filter={(m) => m.birefringent} onChange={(v) => set({ material: v })} />
            <div className="row2">
              <Num label="Diameter" unit="mm" value={e.diameter_mm} onChange={(v) => set({ diameter_mm: v })} />
              <Num label="Thickness" unit="mm" value={e.thickness_mm} onChange={(v) => set({ thickness_mm: v })} />
              <Num label="Optic axis angle" unit="°" value={e.axis_deg} onChange={(v) => set({ axis_deg: v })} title="from horizontal, in the plate plane" />
            </div>
          </Group>
          <WaveplateHelper e={e} set={set} />
          <CoatingEditor title="Coating (both faces)" c={e.coating} onChange={(c) => set({ coating: c })} cat={cat} substrate={e.material} aoi={0} />
        </>
      )}

      {e.kind === "polarizer" && (
        <Group title="Linear polariser (ideal thin film)">
          <div className="row2">
            <Num label="Diameter" unit="mm" value={e.diameter_mm} onChange={(v) => set({ diameter_mm: v })} />
            <Num label="Axis angle" unit="°" value={e.axis_deg} onChange={(v) => set({ axis_deg: v })} />
            <Num label="Pass transmittance" value={e.transmission} onChange={(v) => set({ transmission: v })} />
            <Num label="Extinction ratio" value={e.extinction_ratio} onChange={(v) => set({ extinction_ratio: v })} />
          </div>
        </Group>
      )}

      {e.kind === "aperture" && (
        <Group title="Aperture (perfect absorber)">
          <Num label="Outer size" unit="mm" value={e.outer_mm} onChange={(v) => set({ outer_mm: v })} />
          <HoleEditor h={e.hole} onChange={(h) => set({ hole: h })} />
        </Group>
      )}

      {e.kind === "beam_tube" && <TubeEditor e={e} set={set} />}

      {e.kind === "beam_dump" && (
        <Group title="Beam dump (perfect absorber)">
          <div className="row3">
            <Num label="Width" unit="mm" value={e.width_mm} onChange={(v) => set({ width_mm: v })} />
            <Num label="Height" unit="mm" value={e.height_mm} onChange={(v) => set({ height_mm: v })} />
            <Num label="Depth" unit="mm" value={e.depth_mm} onChange={(v) => set({ depth_mm: v })} />
          </div>
          <Sel label="Thermal material" value={e.thermal ? "__custom" : e.thermal_material}
            options={[...cat.thermal.map((t) => [t.name, t.name] as [string, string]), ["__custom", "Custom…"]]}
            onChange={(v) => {
              if (v === "__custom") set({ thermal: { ...(cat.thermal.find((t) => t.name === e.thermal_material)?.thermal ?? { density: 2700, heat_capacity: 900, conductivity: 150, emissivity: 0.8 }) } } as Partial<Element>);
              else set({ thermal_material: v, thermal: null } as Partial<Element>);
            }} />
          {e.thermal && (
            <div className="row2">
              <Num label="Density" unit="kg/m³" value={e.thermal.density} onChange={(v) => set({ thermal: { ...e.thermal!, density: v } } as Partial<Element>)} />
              <Num label="Heat capacity" unit="J/kgK" value={e.thermal.heat_capacity} onChange={(v) => set({ thermal: { ...e.thermal!, heat_capacity: v } } as Partial<Element>)} />
              <Num label="Conductivity" unit="W/mK" value={e.thermal.conductivity} onChange={(v) => set({ thermal: { ...e.thermal!, conductivity: v } } as Partial<Element>)} />
              <Num label="Emissivity" value={e.thermal.emissivity} onChange={(v) => set({ thermal: { ...e.thermal!, emissivity: v } } as Partial<Element>)} />
              <Num label="Max temp" unit="°C" value={e.thermal.max_temp_c ?? Infinity} onChange={(v) => set({ thermal: { ...e.thermal!, max_temp_c: isFinite(v) ? v : null } } as Partial<Element>)} />
            </div>
          )}
          <div className="row3">
            <Num label="Convection h" unit="W/m²K" value={e.convection_w_m2k} onChange={(v) => set({ convection_w_m2k: v })} title="≈5–10 still air, 20–100 forced air" />
            <Num label="Ambient" unit="°C" value={e.ambient_c} onChange={(v) => set({ ambient_c: v })} />
            <Num label="Exposure" unit="s" value={e.duration_s} onChange={(v) => set({ duration_s: v })} />
          </div>
        </Group>
      )}

      {e.kind === "beam_displacer" && (
        <>
          <Group title="Beam displacer (uniaxial walk-off)">
            <MatSel label="Crystal" value={e.material} cat={cat} filter={(m) => m.birefringent} onChange={(v) => set({ material: v })} />
            <div className="row3">
              <Num label="Width" unit="mm" value={e.width_mm} onChange={(v) => set({ width_mm: v })} />
              <Num label="Height" unit="mm" value={e.height_mm} onChange={(v) => set({ height_mm: v })} />
              <Num label="Length" unit="mm" value={e.length_mm} onChange={(v) => set({ length_mm: v })} />
            </div>
            <Num label="Optic axis from beam axis" unit="°" value={e.axis_deg} onChange={(v) => set({ axis_deg: v })} title="Tilted toward local +x (horizontal). ≈45° maximises the walk-off" />
            <div className="muted small">Exact double refraction: the e-ray's Poynting vector walks off along the axis tilt (horizontal polarisation), the o-ray goes straight.</div>
          </Group>
          <CoatingEditor title="Coating (entry & exit faces)" c={e.coating} onChange={(c) => set({ coating: c })} cat={cat} substrate={e.material} aoi={0} />
        </>
      )}

      {e.kind === "nonlinear_crystal" && (
        <>
          <Group title="Nonlinear crystal (χ⁽²⁾)">
            <MatSel label="Crystal" value={e.material} cat={cat} filter={(m) => m.birefringent} onChange={(v) => set({ material: v })} />
            <Sel label="Process" value={e.process} options={[["shg_i", "SHG type I"], ["shg_ii", "SHG type II"], ["sfg_i", "SFG type I"], ["sfg_ii", "SFG type II"]]} onChange={(v) => set({ process: v })} />
            <div className="row3">
              <Num label="Width" unit="mm" value={e.width_mm} onChange={(v) => set({ width_mm: v })} />
              <Num label="Height" unit="mm" value={e.height_mm} onChange={(v) => set({ height_mm: v })} />
              <Num label="Length" unit="mm" value={e.length_mm} onChange={(v) => set({ length_mm: v })} />
              <Num label="θ (cut angle)" unit="°" value={e.theta_deg} onChange={(v) => set({ theta_deg: v })} title="Angle between optic axis and the crystal's beam axis" />
              <Num label="Axis azimuth" unit="°" value={e.axis_azimuth_deg} onChange={(v) => set({ axis_azimuth_deg: v })} title="Plane of the optic axis: 0 = horizontal, 90 = vertical" />
              <Num label="φ" unit="°" value={e.phi_deg} onChange={(v) => set({ phi_deg: v })} title="Crystal azimuth in d_eff (BBO: 90°, KDP: 45°)" />
            </div>
            <div className="row2">
              <Num label="d_eff override (0 = auto)" unit="pm/V" value={e.d_eff_pm_v ?? 0} onChange={(v) => set({ d_eff_pm_v: v > 0 ? v : null } as Partial<Element>)} />
              <Num label="Solver grid" value={e.grid} onChange={(v) => set({ grid: Math.max(16, Math.round(v)) })} />
            </div>
            <div className="muted small">Coupled-amplitude split-step solver with exact o/e dispersion, walk-off, diffraction, depletion and pulse slicing. The generated beam becomes a new laser source after the exit face.</div>
          </Group>
          <PhaseMatchHelper e={e} set={set} />
          <CoatingEditor title="Coating (entry & exit faces)" c={e.coating} onChange={(c) => set({ coating: c })} cat={cat} substrate={e.material} aoi={0} />
        </>
      )}

      {!["laser_source", "extended_source", "detector", "aperture", "beam_tube"].includes(e.kind) && (
        <LidtEditor l={e.lidt} onChange={(l) => set({ lidt: l } as Partial<Element>)} />
      )}
      {e.kind === "detector" && (
        <Group title="Detector">
          <div className="row2">
            <Num label="Width" unit="mm" value={e.width_mm} onChange={(v) => set({ width_mm: v })} />
            <Num label="Height" unit="mm" value={e.height_mm} onChange={(v) => set({ height_mm: v })} />
            <Num label="Pixels x" value={e.nx} onChange={(v) => set({ nx: Math.max(1, Math.round(v)) })} />
            <Num label="Pixels y" value={e.ny} onChange={(v) => set({ ny: Math.max(1, Math.round(v)) })} />
          </div>
          <Check label="Transparent probe (doesn't block)" value={e.transparent} onChange={(v) => set({ transparent: v })} />
          <Check label="Wave optics (coherent map)" value={e.wave ?? true} onChange={(v) => set({ wave: v } as Partial<Element>)} />
        </Group>
      )}
    </div>
  );
}

function TubeEditor({ e, set }: { e: Extract<Element, { kind: "beam_tube" }>; set: (p: Partial<Element>) => void }) {
  const segs = e.segments;
  const put = (i: number, g: TubeSegment) => set({ segments: segs.map((x, j) => (j === i ? g : x)) } as Partial<Element>);
  const move = (i: number, d: number) => {
    const n = [...segs];
    [n[i], n[i + d]] = [n[i + d], n[i]];
    set({ segments: n } as Partial<Element>);
  };
  const st = tubeStations(segs, 3);
  const end = st[st.length - 1];
  const w = (p: [number, number, number]) => toWorld(e, p).map((v) => fmt(v, 4)).join(", ");
  const dir = (t: [number, number, number]) => { const o = toWorld(e, [0, 0, 0]), q = toWorld(e, t); return [0, 1, 2].map((i) => fmt(q[i] - o[i], 3)).join(", "); };
  const corners = st.filter((p) => p.mitre);
  return (
    <Group title="Beam tube (perfect absorber)">
      <div className="row2">
        <Num label="Inner diameter" unit="mm" value={e.inner_diameter_mm} onChange={(v) => set({ inner_diameter_mm: v } as Partial<Element>)} />
        <Num label="Wall" unit="mm" value={e.wall_mm} onChange={(v) => set({ wall_mm: v } as Partial<Element>)} />
      </div>
      <div className="muted small">Starts at the element position heading along its axis. Bend direction: 0° = sideways (local +x), 90° = up (local +y). Radius 0 = mitred corner (elbow for a fold mirror).</div>
      {segs.map((g, i) => (
        <div key={i} className="tube-seg">
          <div className="tube-head">
            <span>{i + 1}. {g.type === "straight" ? "Straight" : g.radius_mm === 0 ? "Mitred corner" : "Bend"}</span>
            <span className="tube-btns">
              <button className="mini" disabled={i === 0} onClick={() => move(i, -1)} title="move up">↑</button>
              <button className="mini" disabled={i === segs.length - 1} onClick={() => move(i, 1)} title="move down">↓</button>
              <button className="mini" disabled={segs.length === 1} onClick={() => set({ segments: segs.filter((_, j) => j !== i) } as Partial<Element>)} title="remove">✕</button>
            </span>
          </div>
          {g.type === "straight" ? (
            <Num label="Length" unit="mm" value={g.length_mm} onChange={(v) => put(i, { ...g, length_mm: v })} />
          ) : (
            <div className="row3">
              <Num label="Radius" unit="mm" value={g.radius_mm} onChange={(v) => put(i, { ...g, radius_mm: v })} title="centreline radius; 0 = mitred corner" />
              <Num label="Angle" unit="°" value={g.angle_deg} onChange={(v) => put(i, { ...g, angle_deg: v })} />
              <Num label="Toward" unit="°" value={g.toward_deg} onChange={(v) => put(i, { ...g, toward_deg: v })} title="0 = local +x (sideways), 90 = local +y (up), 180, 270" />
            </div>
          )}
        </div>
      ))}
      <div className="row3">
        <button className="mini" onClick={() => set({ segments: [...segs, { type: "straight", length_mm: 100 }] } as Partial<Element>)}>+ straight</button>
        <button className="mini" onClick={() => set({ segments: [...segs, { type: "bend", radius_mm: Math.max(50, 3 * (e.inner_diameter_mm / 2 + e.wall_mm)), angle_deg: 90, toward_deg: 0 }] } as Partial<Element>)}>+ bend</button>
        <button className="mini" onClick={() => set({ segments: [...segs, { type: "bend", radius_mm: 0, angle_deg: 90, toward_deg: 0 }, { type: "straight", length_mm: 100 }] } as Partial<Element>)}>+ mitred corner</button>
      </div>
      <div className="muted small">
        Length {fmt(end.s, 4)} mm · exit at ({w(end.c)}) mm heading ({dir(end.t)})
        {corners.map((p, i) => {
          // fold mirror: its local +z (back) must point along t_in − t_out (world); local z = (cos p cos y, cos p sin y, sin p)
          const o = toWorld(e, [0, 0, 0]), a = toWorld(e, p.tIn!), b = toWorld(e, p.t);
          const d = [0, 1, 2].map((k) => (a[k] - o[k]) - (b[k] - o[k])), l = Math.hypot(d[0], d[1], d[2]);
          const pitch = (Math.asin(d[2] / l) * 180) / Math.PI, yaw = (Math.atan2(d[1], d[0]) * 180) / Math.PI;
          return <div key={i}>Corner {i + 1} at ({w(p.c)}) mm — a fold mirror there needs yaw {fmt(yaw, 4)}°, pitch {fmt(pitch, 4)}°</div>;
        })}
      </div>
    </Group>
  );
}

function HoleEditor({ h, onChange }: { h: Hole; onChange: (h: Hole) => void }) {
  return (
    <>
      <Sel label="Opening" value={h.type} options={[["circle", "Circular"], ["rect", "Rectangular / slit"]]} onChange={(t) => onChange(t === "circle" ? { type: "circle", diameter_mm: 5 } : { type: "rect", width_mm: 1, height_mm: 10 })} />
      {h.type === "circle" && <Num label="Diameter" unit="mm" value={h.diameter_mm} onChange={(v) => onChange({ ...h, diameter_mm: v })} />}
      {h.type === "rect" && (
        <div className="row2">
          <Num label="Width" unit="mm" value={h.width_mm} onChange={(v) => onChange({ ...h, width_mm: v })} />
          <Num label="Height" unit="mm" value={h.height_mm} onChange={(v) => onChange({ ...h, height_mm: v })} />
        </div>
      )}
    </>
  );
}

function BeamInfo({ e }: { e: Extract<Element, { kind: "laser_source" }> }) {
  const lam = ("center_nm" in e.spectrum ? e.spectrum.center_nm : "wl_nm" in e.spectrum && typeof e.spectrum.wl_nm === "number" ? e.spectrum.wl_nm : 600) * 1e-6;
  const rows = [0, 1].map((a) => {
    const th = (e.m2[a] * lam) / (Math.PI * e.waist_mm[a]);
    const zr = (Math.PI * e.waist_mm[a] ** 2) / (e.m2[a] * lam);
    return { th, zr };
  });
  return (
    <div className="muted small">
      Divergence (1/e² half-angle): {fmt(rows[0].th * 1e3, 4)} × {fmt(rows[1].th * 1e3, 4)} mrad · Rayleigh range: {fmt(rows[0].zr, 4)} × {fmt(rows[1].zr, 4)} mm (vacuum λ)
    </div>
  );
}

function EmissionEditor({ em, avg, onChange }: { em: Emission; avg: number; onChange: (e: Emission) => void }) {
  const k = em.type === "pulsed" ? (em.shape === "sech2" ? 0.8814 : em.shape === "square" ? 1 : 2 * Math.sqrt(Math.LN2 / Math.PI)) : 1;
  return (
    <Group title="Temporal mode">
      <Sel label="Operation" value={em.type} options={[["cw", "Continuous wave"], ["pulsed", "Pulsed"]]}
        onChange={(t) => onChange(t === "cw" ? { type: "cw" } : { type: "pulsed", duration_s: 1e-8, rep_rate_hz: 10, shape: "gaussian" })} />
      {em.type === "pulsed" && (
        <>
          <div className="row2">
            <Num label="Pulse duration (FWHM)" unit="s" value={em.duration_s} min={1e-16} onChange={(v) => onChange({ ...em, duration_s: v })} />
            <Num label="Repetition rate" unit="Hz" value={em.rep_rate_hz} min={1e-9} onChange={(v) => onChange({ ...em, rep_rate_hz: v })} />
            <Num label="≙ pulse energy" unit="J" value={avg / em.rep_rate_hz} onChange={(v) => onChange({ ...em, rep_rate_hz: v > 0 ? avg / v : em.rep_rate_hz })} title="Edit to set the repetition rate for the current average power" />
            <Sel label="Pulse shape" value={em.shape ?? "gaussian"} options={[["gaussian", "Gaussian"], ["sech2", "sech²"], ["square", "Flat-top"]]} onChange={(v) => onChange({ ...em, shape: v })} />
          </div>
          <Check label="Single longitudinal mode (seeded)" value={!!em.single_longitudinal_mode} onChange={(v) => onChange({ ...em, single_longitudinal_mode: v })} />
          <div className="muted small">Unseeded (multimode) Q-switched lasers have mode-beating spikes that lower bulk damage thresholds about 4× (Smith &amp; Do, Appl. Opt. 47, 4812 (2008)); leave unticked unless the laser is injection-seeded.</div>
          <div className="muted small">Peak power ≈ {fmt((k * avg) / em.rep_rate_hz / em.duration_s, 4)} W — used for the ionisation / breakdown check along the beam.</div>
        </>
      )}
    </Group>
  );
}

function AssemblyEditor({ e, set, cat }: { e: Extract<Element, { kind: "assembly" }>; set: (p: Partial<Element>) => void; cat: Catalog }) {
  const upd = (i: number, p: Partial<StackSurface>) => set({ surfaces: e.surfaces.map((s, j) => (j === i ? { ...s, ...p } : s)) } as Partial<Element>);
  const [open, setOpen] = useState<number | null>(null);
  return (
    <>
      <Group title={`Imported part ${e.part_number}`}>
        <div className="muted small">{e.description}</div>
        {e.notes.map((n, i) => <div key={i} className="muted small">• {n}</div>)}
      </Group>
      <Group title="Optical prescription (exact surfaces)">
        <table className="tbl">
          <thead><tr><th>#</th><th>z</th><th>R</th><th>semi-Ø</th><th>after</th><th /></tr></thead>
          <tbody>
            {e.surfaces.map((s, i) => (
              <tr key={i}>
                <td>{i + 1}</td><td>{fmt(s.z_mm, 4)}</td><td>{Math.abs(s.radius_mm) > 1e12 ? "∞" : fmt(s.radius_mm, 5)}</td><td>{fmt(s.semi_diameter_mm, 4)}</td>
                <td>{s.mirror ? "mirror" : s.material_after ?? "air"}</td>
                <td><button className="mini" onClick={() => setOpen(open === i ? null : i)}>{open === i ? "close" : "edit"}</button></td>
              </tr>
            ))}
          </tbody>
        </table>
        {e.surfaces.length === 0 && <div className="muted small">Mechanical part only (no optical surfaces).</div>}
      </Group>
      {open !== null && e.surfaces[open] && (() => {
        const s = e.surfaces[open];
        const sub = s.material_after ?? (open > 0 ? e.surfaces[open - 1].material_after : null) ?? "N-BK7";
        return (
          <>
            <Group title={`Surface ${open + 1}`}>
              <div className="row2">
                <Num label="Radius" unit="mm" value={s.radius_mm} onChange={(v) => upd(open, { radius_mm: v })} />
                <Num label="Conic" value={s.conic} onChange={(v) => upd(open, { conic: v })} />
                <Num label="Semi-diameter" unit="mm" value={s.semi_diameter_mm} onChange={(v) => upd(open, { semi_diameter_mm: v })} />
                <Num label="Vertex z" unit="mm" value={s.z_mm} onChange={(v) => upd(open, { z_mm: v })} />
              </div>
              {s.material_after && <MatSel label="Material after" value={s.material_after} cat={cat} onChange={(v) => upd(open, { material_after: v })} />}
            </Group>
            <CoatingEditor title={`Coating, surface ${open + 1}`} c={s.coating} onChange={(c) => upd(open, { coating: c })} cat={cat} substrate={sub} aoi={0} />
          </>
        );
      })()}
      <Group title="Mechanical parts (from STEP)">
        {e.meshes.length === 0 && <div className="muted small">none</div>}
        {e.meshes.map((m, i) => (
          <div className="row3" key={i}>
            <span className="small">{m.name} <span className="muted">({(m.indices.length / 3).toLocaleString()} tris)</span></span>
            <select value={m.role} onChange={(ev) => set({ meshes: e.meshes.map((q, j) => (j === i ? { ...q, role: ev.target.value as "absorber" | "display" } : q)) } as Partial<Element>)}>
              <option value="absorber">absorbs light</option>
              <option value="display">display only</option>
            </select>
          </div>
        ))}
      </Group>
    </>
  );
}


/** Paraxial focal data of the element (engine trace through its real surfaces). */
function FocalInfo({ q }: { q: ElementParaxial }) {
  const same = q.efl_mm[0] != null && q.efl_mm[1] != null && Math.abs(q.efl_mm[0]! - q.efl_mm[1]!) < 1e-6 * Math.abs(q.efl_mm[0]!);
  const axes = same ? [0] : [0, 1];
  const v = (x: number | null) => (x == null ? "∞" : `${fmt(x, 5)} mm`);
  return (
    <div className="focal-info">
      {axes.map((k) => (
        <div key={k}>
          {!same && <b>{k === 0 ? "x (horizontal): " : "y (vertical): "}</b>}
          f = <b>{v(q.efl_mm[k])}</b> · BFL {v(q.bfl_mm[k])}{q.ffl_mm[k] != null ? ` · FFL ${v(q.ffl_mm[k])}` : ""}
        </div>
      ))}
      <div className="muted small">at {fmt(q.wavelength_nm, 5)} nm (the beam reaching it) · F′ ◆ and F ◇ are drawn on the table; BFL/FFL from the last/first vertex, negative = virtual</div>
    </div>
  );
}

/** Mirror fold helper: yaw that sends the incoming main beam in a chosen direction. */
function FoldHelper({ e, result, elements, set }: { e: Extract<Element, { kind: "mirror" }>; result: SimResult; elements: Element[]; set: (p: Partial<Element>) => void }) {
  // incoming direction of the beam at this mirror, from the caustic chief path
  let a: number | null = null;
  for (const c of result.caustics) {
    if (!c.surfaces.some((s) => s.element_id === e.id)) continue;
    const pts = c.path_points;
    let k = -1, best = Infinity;
    pts.forEach((p, i) => { const d = Math.hypot(p[0] - e.position[0], p[1] - e.position[1]); if (d < best) { best = d; k = i; } });
    if (k > 0) { a = Math.atan2(pts[k][1] - pts[k - 1][1], pts[k][0] - pts[k - 1][0]); break; }
  }
  const [target, setTarget] = useState("");
  if (a == null) return null;
  const toward = (b: number) => {
    // fold yaw = atan2(sin a − sin b, cos a − cos b) (mirror normal bisects in- and outgoing beams)
    const yaw = (Math.atan2(Math.sin(a!) - Math.sin(b), Math.cos(a!) - Math.cos(b)) * 180) / Math.PI;
    set({ yaw: Math.round(yaw * 1000) / 1000, pitch: 0 });
  };
  const deg = (v: number) => `${fmt(((v * 180) / Math.PI + 360) % 360, 4)}°`;
  return (
    <Group title="Fold the beam (incoming direction from the last run)">
      <div className="muted small">Beam arrives heading {deg(a)}. Send it toward:</div>
      <div className="row-buttons">
        <button className="mini" onClick={() => toward(0)}>→ +X</button>
        <button className="mini" onClick={() => toward(Math.PI / 2)}>↑ +Y</button>
        <button className="mini" onClick={() => toward(Math.PI)}>← −X</button>
        <button className="mini" onClick={() => toward(-Math.PI / 2)}>↓ −Y</button>
      </div>
      <label className="field">
        <span>element</span>
        <select value={target} onChange={(ev) => {
          setTarget(ev.target.value);
          const t = elements.find((x) => x.id === ev.target.value);
          if (t) toward(Math.atan2(t.position[1] - e.position[1], t.position[0] - e.position[0]));
        }}>
          <option value="">choose…</option>
          {elements.filter((x) => x.id !== e.id).map((x) => <option key={x.id} value={x.id}>{x.name}</option>)}
        </select>
        <em />
      </label>
    </Group>
  );
}
