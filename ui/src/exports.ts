// Export of setups and results: JSON, CSV tables, PNG of the current view, printable HTML report.
import type { DetectorResult, Element, Scene, SimResult } from "./types";
import { toJson } from "./api";

export function download(name: string, data: string | Blob, mime = "text/plain") {
  const blob = typeof data === "string" ? new Blob([data], { type: mime }) : data;
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob);
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 5000);
}

const q = (s: string) => (/[",\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s);
const row = (xs: (string | number | null | undefined)[]) => xs.map((x) => (x == null ? "" : typeof x === "number" ? (isFinite(x) ? String(x) : "") : q(x))).join(",");
const nameOf = (els: Element[], id: string) => {
  const e = els.find((x) => x.id === id);
  if (e) return e.name || id;
  const g = els.find((x) => id.startsWith(`${x.id} `));
  return g ? `${g.name || g.id}${id.slice(g.id.length)}` : id;
};

export function resultJson(r: SimResult): string {
  return JSON.stringify(JSON.parse(toJson(r)), null, 1);
}

/** Detector irradiance map (W/mm²): first column y-centre, header row x-centres, top row = +y. */
export function detectorCsv(d: DetectorResult, map: number[] = d.irradiance, kind = "ray trace"): string {
  const dx = d.width_mm / d.nx, dy = d.height_mm / d.ny;
  const xs = Array.from({ length: d.nx }, (_, i) => -d.width_mm / 2 + (i + 0.5) * dx);
  const lines = [
    `# detector ${d.name || d.id} (${kind}); irradiance in W/mm²; power ${d.power_w} W; centroid ${d.centroid_mm.join(" ")} mm; w2σ ${d.w_2sigma_mm.join(" ")} mm`,
    row(["y_mm \\ x_mm", ...xs]),
  ];
  for (let j = d.ny - 1; j >= 0; j--) lines.push(row([-d.height_mm / 2 + (j + 0.5) * dy, ...map.slice(j * d.nx, (j + 1) * d.nx)]));
  return lines.join("\n");
}

export function causticCsv(r: SimResult): string {
  const out = [row(["source", "wavelength_nm", "s_mm", "x_mm", "y_mm", "z_mm", "wx_mm", "wy_mm", "w_major_mm", "w_minor_mm", "peak_intensity_w_cm2"])];
  for (const c of r.caustics) for (const s of c.samples) out.push(row([c.source_id, c.wavelength_nm, s.s, ...s.pos, s.wx, s.wy, s.w_major, s.w_minor, s.intensity_w_cm2]));
  return out.join("\n");
}

export function budgetCsv(r: SimResult, els: Element[]): string {
  const L = r.accounting.launched_w || 1;
  const out = [row(["destination", "kind", "power_w", "fraction"])];
  for (const d of r.detectors) out.push(row([nameOf(els, d.id), "detector", d.power_w, d.fraction]));
  for (const e of r.elements) out.push(row([nameOf(els, e.id), "absorbed", e.absorbed_w, e.absorbed_fraction]));
  const a = r.accounting;
  for (const [k, v] of [["escaped", a.escaped_w], ["below threshold", a.below_threshold_w], ["roulette (statistical)", a.roulette_w ?? 0], ["max interactions", a.max_depth_w], ["converted (nonlinear)", a.converted_w ?? 0], ["unaccounted", a.unaccounted_w]] as [string, number][])
    out.push(row([k, "accounting", v, v / L]));
  out.push(row(["launched", "accounting", a.launched_w, 1]));
  return out.join("\n");
}

export function safetyCsv(r: SimResult, els: Element[]): string {
  const s = r.safety;
  if (!s) return "";
  const out = [row(["check", "source", "element", "surface", "value", "threshold", "unit", "ratio", "level", "note"])];
  for (const d of s.damage) out.push(row([`LIDT ${d.kind}`, d.source_id, nameOf(els, d.element_id), d.surface, d.value, d.threshold, d.unit, d.ratio, d.level, d.note]));
  for (const b of s.b_integral) out.push(row(["B-integral", b.source_id, "", "", b.total_rad, 1, "rad", b.total_rad, b.level, b.contributions.map(([k, v]) => `${k}: ${v.toExponential(3)}`).join("; ")]));
  for (const t of s.thermal_lens) out.push(row(["thermal lens", "", nameOf(els, t.element_id), "", t.focal_length_mm ?? NaN, "", "mm (f)", t.opd_waves ?? NaN, t.level, `${t.heat_w} W absorbed; ${t.note}`]));
  for (const g of s.ghosts?.foci ?? []) out.push(row([g.element_id ? (g.main_beam ? "bulk (main beam)" : "bulk (ghost)") : "air (ghost)", g.source_id, g.element_id ? nameOf(els, g.element_id) : "air", `${g.path} @ (${g.pos.map((x) => x.toFixed(3)).join(", ")}) mm`, g.intensity_w_cm2, g.threshold_w_cm2 ?? NaN, "W/cm²", g.ratio ?? NaN, g.level, `power fraction ${g.power_fraction.toExponential(3)}; ${g.note}`]));
  for (const d of s.ghosts?.damage ?? []) out.push(row([`LIDT ${d.kind} (ghost)`, d.source_id, nameOf(els, d.element_id), d.surface, d.value, d.threshold, d.unit, d.ratio, d.level, d.note]));
  return out.join("\n");
}

/** PNG of the visible view (2D table or 3D). */
export function viewPng(): string | null {
  const c = document.querySelector<HTMLCanvasElement>(".viewport canvas");
  try { return c ? c.toDataURL("image/png") : null; } catch { return null; }
}

const esc = (s: string) => s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]!));
const f = (v: number | null | undefined, d = 4) => (v == null || !isFinite(v) ? "–" : Math.abs(v) >= 1e5 || (Math.abs(v) < 1e-3 && v !== 0) ? v.toExponential(d - 1) : Number(v.toPrecision(d)).toString());
const tbl = (head: string[], rows: (string | number)[][]) =>
  `<table><thead><tr>${head.map((h) => `<th>${esc(h)}</th>`).join("")}</tr></thead><tbody>${rows.map((r) => `<tr>${r.map((c) => `<td>${typeof c === "number" ? f(c) : esc(c)}</td>`).join("")}</tr>`).join("")}</tbody></table>`;

export function reportHtml(scene: Scene, r: SimResult): string {
  const els = scene.elements;
  const png = viewPng();
  const L = r.accounting.launched_w || 1;
  const sec: string[] = [];
  sec.push(`<h2>Setup</h2>${tbl(["Element", "Type", "x (mm)", "y (mm)", "z (mm)", "yaw (°)", "enabled"], els.map((e) => [e.name || e.id, e.kind, e.position[0], e.position[1], e.position[2], e.yaw, e.enabled ? "yes" : "no"]))}`);
  if (png) sec.push(`<img src="${png}" alt="view"/>`);
  sec.push(`<h2>Sources</h2>${tbl(["Source", "Power (W)", "Mean λ (nm)", "Coherence length (mm)", "Rays", "Generated by"], r.sources.map((s) => [nameOf(els, s.id), s.power_w, s.mean_wavelength_nm, s.coherence_length_mm ?? Infinity, s.rays, s.generated_by ? nameOf(els, s.generated_by) : ""]))}`);
  const a = r.accounting;
  sec.push(`<h2>Power budget</h2>${tbl(["Destination", "Power (W)", "Fraction (%)"], [
    ...r.detectors.map((d) => [`detector ${nameOf(els, d.id)}`, d.power_w, 100 * d.fraction]),
    ...r.elements.map((e) => [`absorbed in ${nameOf(els, e.id)}`, e.absorbed_w, 100 * e.absorbed_fraction]),
    ["escaped", a.escaped_w, (100 * a.escaped_w) / L],
    ["converted (nonlinear)", a.converted_w ?? 0, (100 * (a.converted_w ?? 0)) / L],
    ["below threshold / max interactions", a.below_threshold_w + a.max_depth_w, (100 * (a.below_threshold_w + a.max_depth_w)) / L],
    ["unaccounted", a.unaccounted_w, (100 * a.unaccounted_w) / L],
  ])}`);
  if (r.detectors.length) sec.push(`<h2>Detectors</h2>${tbl(["Detector", "Power (W)", "Peak (W/cm²)", "Centroid x/y (mm)", "w2σ x/y (mm)", "DOP"], r.detectors.map((d) => [nameOf(els, d.id), d.power_w, d.peak_irradiance_w_mm2 * 100, `${f(d.centroid_mm[0])} / ${f(d.centroid_mm[1])}`, `${f(d.w_2sigma_mm[0])} / ${f(d.w_2sigma_mm[1])}`, d.dop]))}`);
  for (const c of r.caustics) {
    sec.push(`<h3>Beam ${esc(nameOf(els, c.source_id))} — ${f(c.wavelength_nm, 6)} nm</h3>${tbl(["Waist", "s (mm)", "w₀ (µm)", "z_R (mm)", "medium"], c.waists.map((w) => [w.axis, w.s, w.w0_mm * 1e3, w.rayleigh_mm, w.medium]))}`);
    if (c.breakdown) sec.push(`<p>Air ionisation: <b>${esc(c.breakdown.level)}</b> — peak ${f(c.breakdown.max_intensity_w_cm2)} W/cm² (caution ${f(c.breakdown.caution_w_cm2)}, likely ${f(c.breakdown.likely_w_cm2)}).</p>`);
  }
  if (r.safety) {
    const s = r.safety;
    sec.push(`<h2>Safety</h2>`);
    if (s.damage.length) sec.push(`<h3>Laser-induced damage</h3>${tbl(["Source", "Surface", "Check", "Value", "Scaled LIDT", "Unit", "Ratio (%)", "Level"], s.damage.map((d) => [d.source_id, d.surface, d.kind, d.value, d.threshold, d.unit, 100 * d.ratio, d.level]))}`);
    if (s.b_integral.length) sec.push(`<h3>B-integral</h3>${tbl(["Source", "Peak power (W)", "B (rad)", "Largest contribution", "Level"], s.b_integral.map((b) => [b.source_id, b.peak_power_w, b.total_rad, b.contributions[0] ? `${b.contributions[0][0]} (${f(b.contributions[0][1])} rad)` : "–", b.level]))}`);
    if (s.thermal_lens.length) sec.push(`<h3>Thermal lensing</h3>${tbl(["Element", "Absorbed (W)", "Beam radius (mm)", "f_th (mm)", "OPD (waves)", "Level"], s.thermal_lens.map((t) => [nameOf(els, t.element_id), t.heat_w, t.beam_radius_mm, t.focal_length_mm ?? NaN, t.opd_waves ?? NaN, t.level]))}`);
  }
  if (r.conversions?.length) sec.push(`<h2>Frequency conversion</h2>${tbl(["Crystal", "Process", "Inputs (nm)", "Output (nm)", "P_in avg (W)", "P_out avg (W)", "η (%)", "θ (°)", "ΔkL (rad)", "d_eff (pm/V)", "walk-off (mrad)"], r.conversions.map((c) => [nameOf(els, c.crystal_id), c.process, c.input_wavelengths_nm.map((x) => f(x, 6)).join(" + "), c.output_wavelength_nm, c.input_avg_power_w, c.output_avg_power_w, 100 * c.efficiency, c.theta_deg, c.delta_k_l_rad, c.d_eff_pm_v, c.walkoff_mrad]))}`);
  if (r.warnings.length) sec.push(`<h2>Warnings</h2><ul>${r.warnings.map((w) => `<li>${esc(w)}</li>`).join("")}</ul>`);
  sec.push(`<p class="muted">${r.stats.rays_traced.toLocaleString()} rays, ${r.stats.segments_traced.toLocaleString()} segments, ${f(r.stats.elapsed_ms)} ms, settings: ${esc(JSON.stringify({ rays: scene.settings.rays_per_source, mode: scene.settings.mode, seed: scene.settings.seed, wave: scene.settings.wave?.enabled }))}</p>`);
  return `<!doctype html><html><head><meta charset="utf-8"><title>Optic Sim report</title><style>
body{font:13px/1.45 system-ui,sans-serif;margin:24px;color:#111;max-width:1100px}
h1{font-size:20px}h2{font-size:16px;margin-top:22px;border-bottom:1px solid #ccc}h3{font-size:14px}
table{border-collapse:collapse;margin:6px 0;font-size:12px}td,th{border:1px solid #ccc;padding:2px 6px;text-align:left}th{background:#f2f2f2}
img{max-width:100%;border:1px solid #ccc;margin:8px 0;background:#0d1117}.muted{color:#666}
@media print{h2{break-after:avoid}table{break-inside:avoid}}
</style></head><body><h1>Optic Sim report</h1><p class="muted">${esc(new Date().toLocaleString())}</p>${sec.join("\n")}</body></html>`;
}
