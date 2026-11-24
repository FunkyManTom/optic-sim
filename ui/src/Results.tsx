// Numerical + graphical results: power accounting, detectors, beam caustics, thermal.
import { useState } from "react";
import type { Element, SimResult } from "./types";
import { Heatmap, LineChart } from "./charts";
import { fmt, fmtPower, wavelengthRGB } from "./geom";

type Tab = "power" | "detectors" | "beam" | "wave" | "thermal" | "safety" | "conversion" | "log";

const lvlClass = (l: string) => (l === "ok" ? "lvl-ok" : l === "caution" || l === "noticeable" ? "lvl-caution" : l === "unknown" ? "muted" : "lvl-bad");

/** Show element names instead of internal ids in engine messages. */
export function withNames(w: string, elements: Element[]): string {
  let out = w;
  for (const e of [...elements].sort((a, b) => b.id.length - a.id.length)) if (e.name && out.includes(e.id)) out = out.split(e.id).join(e.name);
  return out;
}

type Locate = (pos: [number, number, number] | null, id: string | null) => void;

/** Location and element mentioned in a warning: "(x, y, z) mm" and an element name or id. */
function warningTarget(w: string, elements: Element[]): { pos: [number, number, number] | null; id: string | null } {
  const m = w.match(/\((-?[\d.e+-]+), (-?[\d.e+-]+), (-?[\d.e+-]+)\) mm/);
  const pos = m ? ([Number(m[1]), Number(m[2]), Number(m[3])] as [number, number, number]) : null;
  // a mentioned name beats a mentioned id (sources are referred to by id); among names the
  // longest wins ("L1" must not match inside "L12")
  const byName = [...elements].filter((e) => e.name && w.includes(e.name)).sort((a, b) => b.name.length - a.name.length)[0];
  const hit = byName ?? elements.find((e) => w.includes(e.id));
  return { pos, id: hit?.id ?? null };
}

export default function Results({ result, elements, selected, onSelect, onLocate }: { result: SimResult | null; elements: Element[]; selected: string | null; onSelect: (id: string) => void; onLocate?: Locate }) {
  const [tab, setTab] = useState<Tab>("power");
  const [log, setLog] = useState(false);
  const [detMode, setDetMode] = useState<"ray" | "wave">("wave");
  if (!result) return <div className="results muted pad">Run the simulation to see results.</div>;
  const name = (id: string) => {
    const e = elements.find((x) => x.id === id);
    if (e) return e.name || id;
    // generated sources are named "<crystal id> SHG 532.0 nm"
    const g = elements.find((x) => id.startsWith(`${x.id} `));
    return g ? `${g.name || g.id}${id.slice(g.id.length)}` : id;
  };
  const L = result.accounting.launched_w || 1;
  const dets = result.detectors;
  const selDet = dets.find((d) => d.id === selected) ?? dets[0];
  const wd = selDet ? result.wave.detectors.find((w) => w.id === selDet.id) : undefined;
  const mode = wd ? detMode : "ray";
  const sf = result.safety;
  const gh = sf?.ghosts;
  const ghostBad = gh ? gh.foci.filter((f) => ["caution", "likely", "damage likely"].includes(f.level)).length + gh.damage.filter((d) => d.level !== "ok").length : 0;
  const safetyBad = sf ? sf.damage.filter((d) => d.level !== "ok").length + sf.b_integral.filter((b) => b.level !== "ok").length + sf.thermal_lens.filter((t) => t.level !== "ok" && t.level !== "unknown").length + ghostBad : 0;
  const tabs: [Tab, string][] = [["power", "Power budget"], ["detectors", `Detectors (${dets.length})`], ["beam", `Beam caustic${result.caustics.some((c) => c.breakdown && c.breakdown.level !== "ok") ? " ⚡" : ""}`], ["wave", `Wave paths (${result.wave.paths.length})`], ["thermal", `Thermal (${result.thermal.length})`], ["safety", `Safety${safetyBad ? ` 🔥${safetyBad}` : ""}`], ["conversion", `Conversion (${result.conversions?.length ?? 0})`], ["log", `Log${result.warnings.length ? ` ⚠${result.warnings.length}` : ""}`]];

  return (
    <div className="results">
      <div className="tabs">
        {tabs.map(([t, l]) => <button key={t} className={tab === t ? "on" : ""} onClick={() => setTab(t)}>{l}</button>)}
        <span className="stats" title={(result.stats.phases_ms ?? []).map(([n, t]) => `${n}: ${fmt(t, 3)} ms`).join("\n")}>{result.stats.rays_traced.toLocaleString()} rays · {result.stats.segments_traced.toLocaleString()} segments · {fmt(result.stats.elapsed_ms, 3)} ms · {result.stats.threads} threads</span>
      </div>
      <div className="tab-body">
        {tab === "power" && (
          <div className="grid2">
            <div>
              <h4>Where the light ends up</h4>
              <table className="tbl">
                <thead><tr><th>Destination</th><th>Power</th><th>Fraction</th><th /></tr></thead>
                <tbody>
                  {dets.map((d) => (
                    <tr key={d.id} onClick={() => onSelect(d.id)} className="click">
                      <td>📷 {name(d.id)}{elements.find((e) => e.id === d.id && e.kind === "detector" && e.transparent) ? " (probe)" : ""}</td>
                      <td>{fmtPower(d.power_w)}</td><td>{fmt(100 * d.fraction, 4)} %</td><td><Bar f={d.fraction} color="var(--ok)" /></td>
                    </tr>
                  ))}
                  {[...result.elements].sort((a, b) => b.absorbed_w - a.absorbed_w).map((e) => (
                    <tr key={e.id} onClick={() => onSelect(e.id)} className="click">
                      <td>▣ absorbed in {name(e.id)}</td><td>{fmtPower(e.absorbed_w)}</td><td>{fmt(100 * e.absorbed_fraction, 4)} %</td><td><Bar f={e.absorbed_fraction} color="var(--warn)" /></td>
                    </tr>
                  ))}
                  {(result.accounting.converted_w ?? 0) > 0 && (
                    <tr><td>⇄ converted to new wavelengths</td><td>{fmtPower(result.accounting.converted_w!)}</td><td>{fmt((100 * result.accounting.converted_w!) / L, 4)} %</td><td><Bar f={result.accounting.converted_w! / L} color="var(--accent)" /></td></tr>
                  )}
                  <tr><td>↗ escaped the setup</td><td>{fmtPower(result.accounting.escaped_w)}</td><td>{fmt((100 * result.accounting.escaped_w) / L, 4)} %</td><td><Bar f={result.accounting.escaped_w / L} color="var(--bad)" /></td></tr>
                  <tr className="dim"><td>below ray-power threshold</td><td>{fmtPower(result.accounting.below_threshold_w)}</td><td>{fmt((100 * result.accounting.below_threshold_w) / L, 3)} %</td><td /></tr>
                  {(result.accounting.roulette_w ?? 0) !== 0 && <tr className="dim" title="Russian roulette for weak ghost branches redistributes power statistically; this net value averages to zero."><td>roulette (statistical, ≈ 0)</td><td>{fmtPower(result.accounting.roulette_w!)}</td><td>{fmt((100 * result.accounting.roulette_w!) / L, 3)} %</td><td /></tr>}
                  <tr className="dim"><td>exceeded max interactions</td><td>{fmtPower(result.accounting.max_depth_w)}</td><td>{fmt((100 * result.accounting.max_depth_w) / L, 3)} %</td><td /></tr>
                  <tr className="dim"><td>unaccounted (should be ≈ 0)</td><td>{fmtPower(result.accounting.unaccounted_w)}</td><td>{fmt((100 * result.accounting.unaccounted_w) / L, 3)} %</td><td /></tr>
                </tbody>
              </table>
              <div className="muted small">Transparent probes record power without absorbing it, so they are not part of the budget sum.{(result.accounting.generated_w ?? 0) > 0 ? ` Fractions refer to all launched power, including ${fmtPower(result.accounting.generated_w!)} generated by frequency conversion (launched as new sources).` : ""}</div>
            </div>
            <div>
              <h4>Sources</h4>
              <table className="tbl">
                <thead><tr><th>Source</th><th>Power</th><th>Mean λ</th><th>Coherence length</th><th>Rays</th></tr></thead>
                <tbody>
                  {result.sources.map((s) => (
                    <tr key={s.id}><td>{name(s.id)}{s.generated_by ? <span className="muted small"> (generated in {name(s.generated_by)})</span> : null}</td><td>{fmtPower(s.power_w)}</td><td>{fmt(s.mean_wavelength_nm, 5)} nm</td><td>{s.coherence_length_mm == null ? "∞" : `${fmt(s.coherence_length_mm, 4)} mm`}</td><td>{s.rays.toLocaleString()}</td></tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        )}

        {tab === "detectors" && (dets.length === 0 ? <div className="muted">Add a detector (camera, power meter or transparent probe).</div> : (
          <div className="grid2">
            <div>
              <div className="det-tabs">
                {dets.map((d) => <button key={d.id} className={d.id === selDet.id ? "on" : ""} onClick={() => onSelect(d.id)}>{name(d.id)}</button>)}
                <span className="seg">
                  <button className={mode === "ray" ? "on" : ""} onClick={() => setDetMode("ray")} title="Incoherent ray-traced irradiance">Rays</button>
                  <button className={mode === "wave" ? "on" : ""} disabled={!wd} onClick={() => setDetMode("wave")} title={wd ? "Coherent physical-optics irradiance (interference + diffraction)" : "No coherent (laser) path reaches this detector"}>Wave</button>
                </span>
                <label className="small"><input type="checkbox" checked={log} onChange={(e) => setLog(e.target.checked)} /> log scale</label>
              </div>
              {mode === "wave" && wd ? (
                <Heatmap data={wd.irradiance} nx={selDet.nx} ny={selDet.ny} width_mm={selDet.width_mm} height_mm={selDet.height_mm} log={log} unit="W/mm²" />
              ) : (
                <Heatmap data={selDet.irradiance} nx={selDet.nx} ny={selDet.ny} width_mm={selDet.width_mm} height_mm={selDet.height_mm} log={log} unit="W/mm²" />
              )}
              <div className="muted small">{mode === "wave" && wd ? `Coherent sum of ${wd.paths} beam path(s); ${result.wave.wavelength_samples} λ sample(s) × ${result.wave.realizations} realisation(s). Pixel-centre sampling — use enough pixels to resolve fringes.` : "Incoherent ray-traced irradiance (no interference / diffraction from hard edges)."}</div>
            </div>
            <div>
              {mode === "wave" && wd && (
                <table className="tbl kv">
                  <tbody>
                    <tr><td>Wave power</td><td>{fmtPower(wd.power_w)} (ray trace: {fmtPower(selDet.power_w)})</td></tr>
                    <tr><td>Peak irradiance</td><td>{fmt(wd.peak_irradiance_w_mm2, 4)} W/mm² = {fmt(wd.peak_irradiance_w_mm2 * 100, 4)} W/cm²</td></tr>
                    <tr><td>Centroid</td><td>x {fmt(wd.centroid_mm[0], 4)} mm, y {fmt(wd.centroid_mm[1], 4)} mm</td></tr>
                    <tr><td>Beam radius (2σ)</td><td>wx {fmt(wd.w_2sigma_mm[0], 4)} mm, wy {fmt(wd.w_2sigma_mm[1], 4)} mm</td></tr>
                  </tbody>
                </table>
              )}
              <table className="tbl kv">
                <tbody>
                  <tr><td>Power</td><td>{fmtPower(selDet.power_w)} ({fmt(100 * selDet.fraction, 5)} % of launched)</td></tr>
                  <tr><td>Peak irradiance</td><td>{fmt(selDet.peak_irradiance_w_mm2, 4)} W/mm² = {fmt(selDet.peak_irradiance_w_mm2 * 100, 4)} W/cm² (pixel-averaged)</td></tr>
                  <tr><td>Centroid</td><td>x {fmt(selDet.centroid_mm[0], 4)} mm, y {fmt(selDet.centroid_mm[1], 4)} mm</td></tr>
                  <tr><td>Beam radius (2σ, ISO 11146)</td><td>wx {fmt(selDet.w_2sigma_mm[0], 4)} mm, wy {fmt(selDet.w_2sigma_mm[1], 4)} mm</td></tr>
                  <tr><td>Primary vs ghost</td><td>{selDet.power_by_order.map((p, i) => `${i === 3 ? "≥3" : i}: ${fmt((100 * p) / Math.max(selDet.power_w, 1e-300), 3)} %`).join(" · ")}</td></tr>
                  <tr><td>Stokes (S1, S2, S3)/S0</td><td>{selDet.stokes.map((s) => fmt(s, 3)).join(", ")} · DOP {fmt(selDet.dop, 3)}</td></tr>
                  <tr><td>Ray hits</td><td>{selDet.hits.toLocaleString()}</td></tr>
                </tbody>
              </table>
              <div className="muted small">Ghost order = number of times the light took the weaker branch of a split (e.g. a Fresnel back-reflection). Stokes in the detector's x (horizontal) / y (up) basis.</div>
              {selDet.spectrum.some((v) => v > 0) && (() => {
                const n = selDet.spectrum.length, [a, b] = selDet.spectrum_nm;
                const x = selDet.spectrum.map((_, i) => a + ((i + 0.5) * (b - a)) / n);
                const dl = (b - a) / n;
                return <LineChart height={130} xLabel="λ (nm)" yLabel="W/nm" series={[{ name: "spectral power", x, y: selDet.spectrum.map((v) => v / dl), color: "var(--accent)" }]} />;
              })()}
            </div>
          </div>
        ))}

        {tab === "beam" && (result.caustics.length === 0 ? <div className="muted">Beam caustics are computed for laser sources.</div> : result.caustics.map((c) => (
          <div key={c.source_id} className="caustic">
            <h4>{name(c.source_id)} — {fmt(c.wavelength_nm, 5)} nm <span className="muted small">(path ends: {c.terminated_by})</span></h4>
            {c.breakdown && (
              <div className={`bd ${c.breakdown.level}`}>
                <b>{c.breakdown.level === "likely" ? "⚡ Air breakdown likely" : c.breakdown.level === "caution" ? "⚡ Ionisation risk" : "✓ Below air-breakdown thresholds"}</b>
                {" — "}peak ≈ {fmt(c.breakdown.max_intensity_w_cm2, 3)} W/cm² at s = {fmt(c.breakdown.max_at_s, 5)} mm (x {fmt(c.breakdown.max_at_pos[0], 4)}, y {fmt(c.breakdown.max_at_pos[1], 4)}).
                Thresholds: caution {fmt(c.breakdown.caution_w_cm2, 2)}, likely {fmt(c.breakdown.likely_w_cm2, 2)} W/cm². Peak power {fmt(c.breakdown.peak_power_w, 4)} W (self-focusing P_cr ≈ {fmt(c.breakdown.self_focusing_power_w, 3)} W).
                <div className="muted small">{c.breakdown.note} Intensity = 2·P_peak·T/(π w₁w₂) from the second-moment beam radii (an aberrated focus has a lower true peak; a multimode beam can have hot spots).</div>
              </div>
            )}
            <LineChart height={190} xLabel="path length s (mm)" yLabel="1/e² radius (mm)"
              markers={c.surfaces.map((s) => ({ x: s.s, label: name(s.element_id).slice(0, 14) })).filter((m, i, arr) => i === 0 || Math.abs(m.x - arr[i - 1].x) > 1e-6)}
              series={[
                { name: "w horizontal", x: c.samples.map((s) => s.s), y: c.samples.map((s) => s.wx), color: "#f78166" },
                { name: "w vertical", x: c.samples.map((s) => s.s), y: c.samples.map((s) => s.wy), color: "#58a6ff", dashed: true },
              ]} />
            <LineChart height={150} logY xLabel="path length s (mm)" yLabel="peak intensity (W/cm²)"
              series={[{ name: "estimated peak intensity", x: c.samples.map((s) => s.s), y: c.samples.map((s) => s.intensity_w_cm2), color: "#ffa657" }]}
              hlines={c.breakdown ? [{ y: c.breakdown.likely_w_cm2, label: "breakdown likely (air)", color: "#f85149" }, { y: c.breakdown.caution_w_cm2, label: "caution", color: "#d29922" }] : []} />
            <div className="grid2">
              <table className="tbl">
                <thead><tr><th>Waist</th><th>at s</th><th>w₀</th><th>Rayleigh</th><th>medium</th></tr></thead>
                <tbody>
                  {c.waists.map((w, i) => <tr key={i}><td>{w.axis}</td><td>{fmt(w.s, 6)} mm</td><td>{fmt(w.w0_mm * 1e3, 4)} µm</td><td>{fmt(w.rayleigh_mm, 4)} mm</td><td>{w.medium}</td></tr>)}
                  {c.waists.length === 0 && <tr><td colSpan={5} className="muted">no waist inside the traced path</td></tr>}
                </tbody>
              </table>
              <table className="tbl">
                <thead><tr><th>Surface</th><th>s</th><th>wx</th><th>wy</th><th /></tr></thead>
                <tbody>
                  {c.surfaces.map((s, i) => <tr key={i}><td>{s.surface}</td><td>{fmt(s.s, 5)}</td><td>{fmt(s.wx, 4)} mm</td><td>{fmt(s.wy, 4)} mm</td><td className="muted">{s.branch}</td></tr>)}
                </tbody>
              </table>
            </div>
            <div className="muted small">Second-moment (ISO 11146) propagation of the Gaussian-Schell beam through the ray-transfer matrices of the real, tilted surfaces along the dominant path (paraxial about the chief ray).</div>
          </div>
        )))}

        {tab === "wave" && (
          <div>
            <div className="muted small">
              Physical-optics propagation: grid {result.wave.grid}², {result.wave.wavelength_samples} wavelength sample(s), {result.wave.realizations} coherence realisation(s), {fmt(result.wave.elapsed_ms, 3)} ms.
              Fields of all paths reaching a detector are summed coherently; wavelengths and M² realisations add incoherently.
            </div>
            <table className="tbl">
              <thead><tr><th>Source</th><th>Beam path</th><th>Power fraction</th></tr></thead>
              <tbody>
                {result.wave.paths.map((p, i) => <tr key={i}><td>{name(p.source_id)}</td><td className="small">{p.description}</td><td>{fmt(100 * p.power_fraction, 4)} %</td></tr>)}
                {result.wave.paths.length === 0 && <tr><td colSpan={3} className="muted">No laser path reaches a detector (or wave optics is disabled in Settings).</td></tr>}
              </tbody>
            </table>
          </div>
        )}

        {tab === "thermal" && (result.thermal.length === 0 ? <div className="muted">Add a beam dump to get a thermal estimate.</div> : (
          <div className="grid2">
            {result.thermal.map((t) => (
              <div key={t.id} className="card">
                <h4>{name(t.id)} <span className="muted small">{t.material}</span></h4>
                <table className="tbl kv">
                  <tbody>
                    <tr><td>Absorbed power</td><td>{fmtPower(t.absorbed_w)}</td></tr>
                    <tr><td>Mass / heat capacity</td><td>{fmt(t.mass_kg * 1e3, 4)} g / {fmt(t.heat_capacity_j_per_k, 4)} J/K</td></tr>
                    <tr><td>Steady-state (bulk)</td><td>{fmt(t.steady_state_c, 4)} °C</td></tr>
                    <tr><td>Time constant</td><td>{fmt(t.time_constant_s, 4)} s</td></tr>
                    <tr><td>Bulk at end of exposure</td><td>{fmt(t.end_temp_c, 4)} °C</td></tr>
                    <tr><td>Spot (2σ radius)</td><td>{fmt(t.spot_radius_mm, 4)} mm → +{fmt(t.spot_rise_k, 4)} K local rise</td></tr>
                    <tr><td>Peak surface estimate</td><td><b>{fmt(t.peak_estimate_c, 4)} °C</b>{t.max_temp_c != null ? ` (limit ${fmt(t.max_temp_c, 4)} °C)` : ""}</td></tr>
                    <tr><td>Biot number</td><td>{fmt(t.biot, 3)}</td></tr>
                  </tbody>
                </table>
                {t.warnings.map((w, i) => <div key={i} className="warn small">⚠ {w}</div>)}
                <LineChart height={150} xLabel="time (s)" yLabel="bulk T (°C)" series={[{ name: "T", x: t.curve.map((c) => c[0]), y: t.curve.map((c) => c[1]), color: "#ffa657" }]} />
                <div className="muted small">Lumped-capacitance model with convection + radiation; local spot rise from the steady Gaussian-source solution on a semi-infinite solid. Rough estimate.</div>
              </div>
            ))}
          </div>
        ))}

        {tab === "safety" && (!sf ? <div className="muted">No safety report.</div> : (
          <div>
            <h4>Laser-induced damage</h4>
            {sf.damage.length === 0 ? <div className="muted small">No element has an LIDT set (Inspector → Damage threshold), or no laser beam reaches one.</div> : (
              <table className="tbl">
                <thead><tr><th>Source</th><th>Surface</th><th>Check</th><th>Value</th><th>Scaled LIDT</th><th>of LIDT</th><th>Level</th></tr></thead>
                <tbody>
                  {[...sf.damage].sort((a, b) => b.ratio - a.ratio).map((d, i) => (
                    <tr key={i} className="click" onClick={() => onSelect(d.element_id)} title={d.note}>
                      <td>{name(d.source_id)}</td><td>{d.surface}</td><td>{d.kind}</td><td>{fmt(d.value, 4)} {d.unit}</td><td>{fmt(d.threshold, 4)} {d.unit}</td>
                      <td><Bar f={Math.min(1, d.ratio)} color={d.ratio >= 1 ? "var(--bad)" : d.ratio >= 0.5 ? "var(--warn)" : "var(--ok)"} /> {fmt(100 * d.ratio, 3)} %</td>
                      <td className={lvlClass(d.level === "damage likely" ? "bad" : d.level)}>{d.level}{d.note ? " *" : ""}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            <h4>Ghost foci &amp; bulk damage</h4>
            {!gh ? <div className="muted small">No ghost analysis in this result.</div> : (
              <>
                <div className="muted small">
                  {gh.paths_analysed} ghost path{gh.paths_analysed === 1 ? "" : "s"} analysed (≥ {fmt(gh.min_power, 2)} of the source power{gh.paths_found > gh.paths_analysed ? `, strongest ${gh.paths_analysed} of ${gh.paths_found}` : ""}{gh.truncated ? ", search truncated" : ""}). For each path and medium the peak irradiance (second-moment Gaussian estimate) is shown; inside optics the main beam is included. Hover a row for the threshold source.
                </div>
                {gh.foci.length === 0 ? <div className="muted small">No laser path to analyse.</div> : (
                  <table className="tbl">
                    <thead><tr><th>Source</th><th>Path</th><th>Where</th><th>Power</th><th>w (1/e²)</th><th>Peak irradiance</th><th>Fluence</th><th>of threshold</th><th>Level</th></tr></thead>
                    <tbody>
                      {gh.foci.slice(0, 40).map((f, i) => {
                        const r = f.ratio;
                        const lv = f.level === "likely" || f.level === "damage likely" ? "bad" : f.level === "unchecked" ? "unknown" : f.level;
                        return (
                          <tr key={i} className="click" onClick={() => (onLocate ? onLocate(f.pos, f.element_id) : f.element_id && onSelect(f.element_id))} title={`${f.note}\n(click: show on the table)`}>
                            <td>{name(f.source_id)}</td>
                            <td className="small">{f.path}</td>
                            <td className="small">{f.element_id ? `inside ${name(f.element_id)} (${f.medium})` : "air"} {f.is_focus ? "· focus" : ""}<br />({fmt(f.pos[0], 4)}, {fmt(f.pos[1], 4)}, {fmt(f.pos[2], 4)}) mm</td>
                            <td>{fmt(f.power_fraction, 3)}</td>
                            <td>{f.w_major_mm < 0.1 ? `${fmt(f.w_major_mm * 1e3, 3)} × ${fmt(f.w_minor_mm * 1e3, 3)} µm` : `${fmt(f.w_major_mm, 3)} × ${fmt(f.w_minor_mm, 3)} mm`}</td>
                            <td>{fmt(f.intensity_w_cm2, 3)} W/cm²</td>
                            <td>{f.fluence_j_cm2 != null ? `${fmt(f.fluence_j_cm2, 3)} J/cm²` : "–"}</td>
                            <td>{r != null ? <><Bar f={Math.min(1, r)} color={r >= 1 ? "var(--bad)" : r >= 0.5 ? "var(--warn)" : "var(--ok)"} /> {fmt(100 * r, 3)} %</> : "–"}</td>
                            <td className={lvlClass(lv)}>{f.level}</td>
                          </tr>
                        );
                      })}
                    </tbody>
                  </table>
                )}
                {gh.foci.length > 40 && <div className="muted small">{gh.foci.length - 40} more rows (all in the results JSON export).</div>}
                {gh.damage.length > 0 && (
                  <table className="tbl">
                    <thead><tr><th>Source</th><th>Surface (ghost)</th><th>Check</th><th>Value</th><th>Scaled LIDT</th><th>of LIDT</th><th>Level</th></tr></thead>
                    <tbody>
                      {[...gh.damage].sort((a, b) => b.ratio - a.ratio).map((d, i) => (
                        <tr key={i} className="click" onClick={() => onSelect(d.element_id)} title={d.note}>
                          <td>{name(d.source_id)}</td><td>{d.surface}</td><td>{d.kind}</td><td>{fmt(d.value, 4)} {d.unit}</td><td>{fmt(d.threshold, 4)} {d.unit}</td>
                          <td><Bar f={Math.min(1, d.ratio)} color={d.ratio >= 1 ? "var(--bad)" : d.ratio >= 0.5 ? "var(--warn)" : "var(--ok)"} /> {fmt(100 * d.ratio, 3)} %</td>
                          <td className={lvlClass(d.level === "damage likely" ? "bad" : d.level)}>{d.level}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
                <div className="muted small">Air: breakdown thresholds as for the main beam. Bulk: peak irradiance vs the element's override or the material's published threshold (1–100 ns pulses, nearest measured λ within 1.5×; ÷4 for unseeded lasers). Ghost foci use first-order optics, so for aberrated ghosts they are upper estimates.</div>
              </>
            )}
            <h4>Beam tubes</h4>
            {!result.tubes?.length ? <div className="muted small">No beam tube in the scene.</div> : (
              <>
                <table className="tbl">
                  <thead><tr><th>Tube</th><th>Length</th><th>On the wall</th><th>Strikes at s</th><th>Peak wall irradiance</th></tr></thead>
                  <tbody>
                    {result.tubes.map((t) => (
                      <tr key={t.id} className="click" onClick={() => onSelect(t.id)}>
                        <td>{t.name}</td><td>{fmt(t.length_mm, 4)} mm</td>
                        <td className={lvlClass(t.absorbed_w > 0 ? "caution" : "ok")}>{t.absorbed_w > 0 ? `${fmtPower(t.absorbed_w)} (${fmt(100 * t.absorbed_fraction, 3)} %)` : "clear"}</td>
                        <td>{t.strike_mm ? `${fmt(t.strike_mm[0], 4)}–${fmt(t.strike_mm[1], 4)} mm` : "–"}</td>
                        <td>{t.absorbed_w > 0 ? `${fmt(t.peak_irradiance_w_cm2, 3)} W/cm² at s ≈ ${fmt(t.peak_at_mm, 4)} mm` : "–"}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
                {result.tubes.filter((t) => t.absorbed_w > 0).map((t) => (
                  <LineChart key={t.id} height={130} xLabel={`${t.name}: arc length from entrance (mm)`} yLabel="W/mm"
                    series={[{ name: t.name, x: t.profile_w_per_mm.map((_, i) => (i + 0.5) * t.bin_mm), y: t.profile_w_per_mm, color: "#ffa657" }]} />
                ))}
                <div className="muted small">Tubes are perfect absorbers. Wall irradiance is for average power (Monte Carlo, Δs × 2.5° wall bins; reads low for beams not much larger than a bin). s is measured along the centreline; near a mitred corner the two legs share s values.</div>
              </>
            )}
            <h4>B-integral (nonlinear phase)</h4>
            <table className="tbl">
              <thead><tr><th>Source</th><th>Peak power</th><th>B total</th><th>Contributions</th><th>Self-focusing</th><th>Level</th></tr></thead>
              <tbody>
                {sf.b_integral.map((b, i) => (
                  <tr key={i}>
                    <td>{name(b.source_id)}</td><td>{fmtPower(b.peak_power_w)}</td><td><b>{fmt(b.total_rad, 3)} rad</b></td>
                    <td className="small">{b.contributions.slice(0, 4).map(([k, v]) => `${name(k)}: ${fmt(v, 3)}`).join(" · ") || "–"}</td>
                    <td className="small">{b.self_focusing.length ? b.self_focusing.map(([m, p]) => `${m}: P > P_cr = ${fmtPower(p)}`).join(" · ") : "below P_cr"}</td>
                    <td className={lvlClass(b.level === "severe" ? "bad" : b.level)}>{b.level}</td>
                  </tr>
                ))}
                {sf.b_integral.length === 0 && <tr><td colSpan={6} className="muted">No laser source.</td></tr>}
              </tbody>
            </table>
            <h4>Thermal lensing</h4>
            {sf.thermal_lens.length === 0 ? <div className="muted small">No transmissive optic absorbs measurable power.</div> : (
              <table className="tbl">
                <thead><tr><th>Element</th><th>Absorbed</th><th>Beam radius</th><th>f_th</th><th>Wavefront error</th><th>Level</th></tr></thead>
                <tbody>
                  {sf.thermal_lens.map((t, i) => (
                    <tr key={i} className="click" onClick={() => onSelect(t.element_id)} title={t.note}>
                      <td>{name(t.element_id)}</td><td>{fmtPower(t.heat_w)}</td><td>{fmt(t.beam_radius_mm, 3)} mm</td>
                      <td>{t.focal_length_mm == null || !isFinite(t.focal_length_mm) ? "–" : `${fmt(t.focal_length_mm / 1000, 3)} m`}</td>
                      <td>{t.opd_waves == null || !isFinite(t.opd_waves) ? "–" : `${fmt(t.opd_waves, 3)} λ`}</td>
                      <td className={lvlClass(t.level === "significant" ? "bad" : t.level)}>{t.level}{t.note ? ` (${t.note})` : ""}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
            <div className="muted small">
              Damage: Gaussian peak fluence 2E/(πw₁w₂) (pulsed) and power per 1/e² diameter (CW) on each surface of the dominant beam path, against the datasheet LIDT scaled ∝√τ and ∝λ (valid ≈10 ps–1 µs).
              B = k₀∫n₂I ds with the peak intensity of the second-moment beam; P_cr = 3.77λ²/(8πn₀n₂).
              Thermal lens f = πKw²/(P·dn/dT) for absorbed power P (bulk + coatings), thermal expansion and stress-optic terms neglected; wavefront error P·dn/dT/(2πKλ). λ/14 ≈ Maréchal criterion.
            </div>
          </div>
        ))}

        {tab === "conversion" && (!result.conversions?.length ? <div className="muted">Add a nonlinear crystal (Components → Nonlinear & crystals) in a laser beam to compute frequency conversion.</div> : (
          <div className="grid2">
            {result.conversions.map((c, i) => (
              <div key={i} className="card">
                <h4>{name(c.crystal_id)} <span className="muted small">{c.process}</span></h4>
                <table className="tbl kv">
                  <tbody>
                    <tr><td>Inputs</td><td>{c.inputs.map((x, j) => `${name(x)} (${fmt(c.input_wavelengths_nm[j], 6)} nm)`).join(" + ")}</td></tr>
                    <tr><td>Output</td><td><b>{fmt(c.output_wavelength_nm, 6)} nm</b> → new source “{name(c.output_source_id)}”</td></tr>
                    <tr><td>Average power in → out</td><td>{fmtPower(c.input_avg_power_w)} → <b>{fmtPower(c.output_avg_power_w)}</b></td></tr>
                    <tr><td>Conversion efficiency</td><td><b>{fmt(100 * c.efficiency, 4)} %</b></td></tr>
                    <tr><td>θ / ΔkL</td><td>{fmt(c.theta_deg, 5)}° / {fmt(c.delta_k_l_rad, 3)} rad</td></tr>
                    <tr><td>d_eff</td><td>{fmt(c.d_eff_pm_v, 4)} pm/V</td></tr>
                    <tr><td>Walk-off</td><td>{fmt(c.walkoff_mrad, 4)} mrad</td></tr>
                    <tr><td>Spectral acceptance (FWHM)</td><td>{fmt(c.acceptance_nm, 3)} nm</td></tr>
                    <tr><td>Output beam w₀ / M²</td><td>{c.output_w0_mm.map((w) => `${fmt(w * 1e3, 4)} µm`).join(" × ")} / {c.output_m2.map((m) => fmt(m, 3)).join(" × ")}</td></tr>
                    {c.output_pulse_s != null && <tr><td>Output pulse (FWHM)</td><td>{fmt(c.output_pulse_s, 4)} s</td></tr>}
                  </tbody>
                </table>
                {c.notes.map((n, j) => <div key={j} className="muted small">• {n}</div>)}
              </div>
            ))}
          </div>
        ))}

        {tab === "log" && (
          <div>
            {result.warnings.length === 0 && <div className="muted">No warnings.</div>}
            {result.warnings.map((w, i) => {
              const t = warningTarget(w, elements);
              const can = !!(onLocate && (t.pos || t.id));
              return <div key={i} className={`warn${can ? " clickable" : ""}`} title={can ? "Show on the table" : undefined} onClick={() => can && onLocate!(t.pos, t.id)}>⚠ {withNames(w, elements)}</div>;
            })}
            <h4>Colour legend</h4>
            <div className="legend">{[405, 450, 488, 532, 589, 633, 700, 1064].map((n) => { const [r, g, b] = wavelengthRGB(n); return <span key={n}><i style={{ background: `rgb(${r * 255},${g * 255},${b * 255})` }} />{n} nm</span>; })}</div>
            <div className="muted small">Ray brightness ∝ √(power fraction). Infrared is drawn magenta, UV violet-grey.</div>
          </div>
        )}
      </div>
    </div>
  );
}

function Bar({ f, color }: { f: number; color: string }) {
  return <div className="bar"><div style={{ width: `${Math.min(100, Math.max(0, f * 100))}%`, background: color }} /></div>;
}
