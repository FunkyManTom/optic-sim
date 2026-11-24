// Simulation settings as a modal dialog: every setting with a short explanation.
import type { ReactNode } from "react";
import type { Scene, Settings } from "./types";
import { DEFAULT_GHOST, DEFAULT_WAVE } from "./types";
import { Num, Sel } from "./Inspector";

function Item({ children, help }: { children: ReactNode; help: ReactNode }) {
  return (
    <div className="set-item">
      <div className="set-ctl">{children}</div>
      <div className="set-help">{help}</div>
    </div>
  );
}

/** Ghost-path presets (cutoff → max paths). */
const GHOST_PRESETS: [string, number, number, string][] = [
  ["1e-3", 1e-3, 32, "≥ 10⁻³, ≤ 32 paths (fast)"],
  ["1e-4", 1e-4, 64, "≥ 10⁻⁴, ≤ 64 paths (default)"],
  ["1e-6", 1e-6, 256, "≥ 10⁻⁶, ≤ 256 paths (thorough)"],
];

export default function SettingsDialog({ scene, onSettings, onAmbient, onClose }: { scene: Scene; onSettings: (p: Partial<Settings>) => void; onAmbient: (a: string) => void; onClose: () => void }) {
  const st = scene.settings;
  const wv = { ...DEFAULT_WAVE, ...(st.wave ?? {}) };
  const setWave = (p: Partial<typeof wv>) => onSettings({ wave: { ...wv, ...p } });
  const gh = { ...DEFAULT_GHOST, ...(st.ghost ?? {}) };
  const ghostKey = GHOST_PRESETS.find((g) => g[1] === gh.min_power && g[2] === gh.max_paths)?.[0] ?? "custom";
  return (
    <div className="modal-bg" onClick={onClose}>
      <div className="modal settings-modal" onClick={(e) => e.stopPropagation()}>
        <div className="modal-head">
          <b>Simulation settings</b>
          <button onClick={onClose} title="Close (settings apply immediately)">✕</button>
        </div>

        <div className="settings-sep">Ray tracing</div>
        <Item help="Rays launched per light source. More rays reduce Monte-Carlo noise on detector maps and absorbed powers (noise ∝ 1/√N) and cost time linearly.">
          <Num label="Rays per source" value={st.rays_per_source} onChange={(v) => onSettings({ rays_per_source: Math.max(1, Math.round(v)) })} />
        </Item>
        <Item help="Split: every partially reflecting surface spawns both a reflected and a transmitted ray, so ghosts are resolved deterministically. Monte Carlo: one branch is chosen at random with probability ∝ power — unbiased and faster, but weak ghosts become noisy.">
          <Sel label="Mode" value={st.mode} options={[["split", "Split (deterministic ghosts)"], ["monte_carlo", "Monte Carlo"]]} onChange={(v) => onSettings({ mode: v })} />
        </Item>
        <Item help="A ray weaker than this fraction of its launch power is stopped; its power is booked as 'below threshold' in the power budget, so nothing is lost silently.">
          <Num label="Min relative power" value={st.min_relative_power} onChange={(v) => onSettings({ min_relative_power: v })} />
        </Item>
        <Item help="Split mode only: branches weaker than this fraction continue by Russian roulette (kept with probability P/cut at power cut). Unbiased, and much faster on tables with many partially reflecting surfaces; e.g. 1e-4. 0 = trace every branch.">
          <Num label="Roulette below" value={st.roulette_relative_power ?? 0} onChange={(v) => onSettings({ roulette_relative_power: Math.max(0, v) })} />
        </Item>
        <Item help="Maximum number of interactions per ray path; deeper paths are stopped and their power is reported as 'depth limit'.">
          <Num label="Max interactions" value={st.max_depth} onChange={(v) => onSettings({ max_depth: Math.round(v) })} />
        </Item>
        <Item help="How many launched rays per source are drawn on the table (with all their branches). Display only — results always use every ray.">
          <Num label="Displayed rays / source" value={st.record_rays} onChange={(v) => onSettings({ record_rays: Math.round(v) })} />
        </Item>
        <Item help="Random seed. The same seed reproduces the same rays, so runs are comparable.">
          <Num label="Seed" value={st.seed} onChange={(v) => onSettings({ seed: Math.round(v) })} />
        </Item>
        <Item help="The server stops a simulation that runs longer than this and says what to reduce.">
          <Num label="Time limit" unit="s" value={st.max_seconds ?? 60} onChange={(v) => onSettings({ max_seconds: Math.max(1, v) })} />
        </Item>
        <Item help="Medium filling the table. Air is standard dry air (15 °C, 1 atm); air-breakdown checks only apply in air.">
          <Sel label="Ambient medium" value={scene.ambient} options={[["Air", "Air (15 °C, 1 atm)"], ["Vacuum", "Vacuum"], ["Water", "Water"]]} onChange={onAmbient} />
        </Item>

        <div className="settings-sep">Ghost foci &amp; bulk damage</div>
        <Item help="Every laser beam path (all reflection/transmission branches and grating orders) carrying at least this fraction of the source power gets its own beam caustic and is checked for air breakdown, damage inside optics and surface LIDT. 10⁻³ keeps strong ghosts only (single reflections off uncoated or poorly coated surfaces); 10⁻⁶ also follows faint double and triple reflections off AR-coated optics. Lower cutoffs take longer.">
          <Sel label="Ghost paths" value={ghostKey} options={[...GHOST_PRESETS.map((g) => [g[0], g[3]] as [string, string]), ...(ghostKey === "custom" ? [["custom", `custom (≥ ${gh.min_power}, ≤ ${gh.max_paths})`] as [string, string]] : [])]}
            onChange={(k) => { const g = GHOST_PRESETS.find((x) => x[0] === k); if (g) onSettings({ ghost: { min_power: g[1], max_paths: g[2] } }); }} />
        </Item>

        <div className="settings-sep">Wave optics (interference &amp; diffraction)</div>
        <Item help="Propagates every significant laser path that reaches a wave-enabled detector as a coherent field, giving interference and diffraction on the detectors (Detectors tab → Wave).">
          <Sel label="Wave optics" value={wv.enabled ? "on" : "off"} options={[["on", "On (lasers)"], ["off", "Off"]]} onChange={(v) => setWave({ enabled: v === "on" })} />
        </Item>
        <Item help="Samples per side of the complex field. Larger grids resolve strongly aberrated or widely spread beams; time grows ≈ N² log N. The log recommends a size when the grid is too coarse.">
          <Sel label="Field grid" value={String(wv.grid)} options={[["128", "128²"], ["256", "256²"], ["512", "512²"], ["1024", "1024²"], ["2048", "2048²"]]} onChange={(v) => setWave({ grid: Number(v) })} />
        </Item>
        <Item help="At most this many beam paths per source are propagated coherently, the strongest first.">
          <Num label="Max coherent paths" value={wv.max_paths} onChange={(v) => setWave({ max_paths: Math.max(1, Math.round(v)) })} />
        </Item>
        <Item help="Paths carrying less than this fraction of the source power are left out of the coherent sum.">
          <Num label="Min path power" value={wv.min_path_power} onChange={(v) => setWave({ min_path_power: v })} />
        </Item>
        <Item help="Wavelength samples across the emission spectrum for temporal coherence (fringe visibility vs path difference). 0 chooses automatically from the path-length differences.">
          <Num label="λ samples (0 = auto)" value={wv.wavelengths} onChange={(v) => setWave({ wavelengths: Math.max(0, Math.round(v)) })} />
        </Item>
        <Item help="Random-tilt realisations that represent partial spatial coherence of beams with M² > 1 (Gaussian-Schell model). More realisations = smoother results.">
          <Num label="M² realisations" value={wv.realizations} onChange={(v) => setWave({ realizations: Math.max(1, Math.round(v)) })} />
        </Item>
        <Item help="Initial grid width in units of the beam's 1/e² diameter. 0 = automatic (√(πN)/2), which balances aliasing against edge truncation.">
          <Num label="Grid fill (0 = auto)" value={wv.fill} onChange={(v) => setWave({ fill: Math.max(0, v) })} />
        </Item>

        <div className="settings-sep">Air-breakdown thresholds</div>
        <Item help="Automatic: order-of-magnitude clean-air thresholds from the pulse duration and wavelength (Morgan 1975, Raizer 1977, Couairon & Mysyrowicz 2007); the caution level covers dust-seeded breakdown. Custom: your own values, e.g. from measurements in your lab.">
          <Sel label="Thresholds" value={st.breakdown ? "custom" : "auto"} options={[["auto", "Automatic (pulse duration, λ)"], ["custom", "Custom"]]}
            onChange={(v) => onSettings({ breakdown: v === "custom" ? { likely_w_cm2: 2e11, caution_w_cm2: 2e9 } : null })} />
        </Item>
        {st.breakdown && (
          <Item help="Peak intensities above 'likely' are flagged as breakdown, above 'caution' as an ionisation risk.">
            <Num label="Breakdown likely" unit="W/cm²" value={st.breakdown.likely_w_cm2} onChange={(v) => onSettings({ breakdown: { ...st.breakdown!, likely_w_cm2: v } })} />
            <Num label="Caution" unit="W/cm²" value={st.breakdown.caution_w_cm2} onChange={(v) => onSettings({ breakdown: { ...st.breakdown!, caution_w_cm2: v } })} />
          </Item>
        )}
        <div className="modal-foot"><span className="muted small">Changes apply immediately and are undoable (Ctrl+Z).</span><button onClick={onClose}>Done</button></div>
      </div>
    </div>
  );
}
