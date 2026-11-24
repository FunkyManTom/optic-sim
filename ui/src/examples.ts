import type { Scene } from "./types";
import { PRESETS, instantiate } from "./presets";

const settings = { rays_per_source: 100000, mode: "split" as const, min_relative_power: 1e-5, max_depth: 64, seed: 1, record_rays: 48, max_display_segments: 60000, caustic_step_mm: 1 };
const P = (label: string) => PRESETS.find((p) => p.label === label)!;

function mk(label: string, x: number, y: number, yaw = 0, name?: string, patch: Record<string, unknown> = {}) {
  const e = instantiate(P(label), [x, y, 0], yaw);
  if (name) e.name = name;
  return Object.assign(e, patch);
}

/** Move a sub-assembly: rotate by `rot` degrees about the table origin, then shift. */
function place(els: ReturnType<typeof mk>[], dx: number, dy: number, rot = 0) {
  const c = Math.cos((rot * Math.PI) / 180), s = Math.sin((rot * Math.PI) / 180);
  for (const e of els) {
    const [x, y, z] = e.position;
    e.position = [c * x - s * y + dx, s * x + c * y + dy, z];
    e.yaw += rot;
  }
  return els;
}

/** Yaw of a flat mirror folding a beam travelling at angle `a` (deg, table plane) into angle `b`. */
const fold = (a: number, b: number) => (Math.atan2(Math.sin((a * Math.PI) / 180) - Math.sin((b * Math.PI) / 180), Math.cos((a * Math.PI) / 180) - Math.cos((b * Math.PI) / 180)) * 180) / Math.PI;

/** Large multi-experiment table (~1.4 × 1.1 m) used as a performance / robustness stress test. */
function stressTable(): Scene {
  const HR = (nm: number) => ({ type: "stack", formula: "(HL)^12 H", design_nm: nm, high: "Ta2O5 (film)", low: "SiO2 (film)", aoi_deg: 45 });
  // ---- A: Q-switched Nd:YAG, attenuator, Galilean ×2, guarded periscope fold, split ----
  const AR = { type: "quarter_wave_ar", material: "MgF2 (film)", design_nm: 1064 };
  const ar2 = { coating1: AR, coating2: AR };
  const yag = [
    mk("Nd:YAG Q-switched 10 ns", 0, 0, 0, "A · Nd:YAG 1 mJ / 10 ns / 1 kHz", { power_w: 1, waist_mm: [1.5, 1.5], m2: [1.3, 1.3], emission: { type: "pulsed", duration_s: 10e-9, rep_rate_hz: 1000, shape: "gaussian" } }),
    mk("Zero-order λ/2 @633 (quartz)", 60, 0, 0, "A · λ/2 @1064 (attenuator)", { thickness_mm: 0.06244, diameter_mm: 25.4, coating: AR }),
    mk("Linear polariser", 100, 0, 0, "A · polariser (attenuator)", { axis_deg: 0 }),
    mk("Iris Ø5 mm", 140, 0, 0, "A · iris Ø8", { hole: { type: "circle", diameter_mm: 8 } }),
    mk("Plano-concave f≈−50 mm", 200, 0, 0, "A · L1 f −50", ar2),
    mk("Plano-convex f≈100 mm", 250, 0, 0, "A · L2 f 100", { r1_mm: Infinity, r2_mm: -51.5, ...ar2 }),
    mk("Beam tube, mitred 90° elbow", 290, 0, 0, "A · guard tube + elbow", { inner_diameter_mm: 34, wall_mm: 2, segments: [{ type: "straight", length_mm: 210 }, { type: "bend", radius_mm: 0, angle_deg: 90, toward_deg: 0 }, { type: "straight", length_mm: 120 }] }),
    mk("Dielectric HR @1064, 45°", 500, 0, fold(0, 90), "A · HR fold 1"),
    mk("Transparent probe plane", 500, 140, 90, "A · probe after fold", { width_mm: 30, height_mm: 30, nx: 96, ny: 96, wave: false }),
    mk("Cube beamsplitter 50:50", 500, 200, 90, "A · BS 50:50 (1\")", { size_mm: 25.4, face_coating: AR }),
    // arm 1 (transmitted, +Y): SHG, dichroic separation, focus
    mk("BBO SHG 1064→532 (type I)", 500, 280, 90, "A1 · BBO SHG 10×10×4", { width_mm: 10, height_mm: 10, coating: AR, axis_azimuth_deg: 90 }),
    mk("Dielectric HR @1064, 45°", 500, 360, fold(90, 0), "A1 · dichroic HR532 / T1064", { coating: HR(532) }),
    mk("Beam dump (black Al)", 500, 480, 90, "A1 · 1064 dump"),
    mk("Transparent probe plane", 560, 360, 0, "A1 · 532 probe", { width_mm: 20, height_mm: 20, nx: 96, ny: 96, wave: false }),
    mk("Plano-convex f≈100 mm", 620, 360, 0, "A1 · 532 focus lens"),
    mk("Camera / screen", 718, 360, 0, "A1 · 532 focal camera", { width_mm: 1, height_mm: 1, nx: 128, ny: 128 }),
    // arm 2 (reflected, −X): uncoated window as a ~8 % pick-off → profiler, rest to a dump
    mk("Window / plate", 420, 200, 180 + 45, "A2 · pick-off window 45°"),
    mk("Camera / screen", 420, 290, 90, "A2 · beam profiler", { width_mm: 20, height_mm: 20, nx: 128, ny: 128, wave: false }),
    mk("Beam dump (black Al)", 340, 200, 180, "A2 · dump"),
  ];
  // ---- B: HeNe Michelson (wave optics fringes) ----
  const mich = place([
    mk("HeNe laser 632.8 nm", 0, 0, 0, "B · HeNe", { waist_mm: [1.5, 1.5] }),
    mk("Cube beamsplitter 50:50", 100, 0, 0, "B · BS"),
    mk("Flat mirror, protected Ag", 150, 0, 0, "B · M1"),
    mk("Flat mirror, protected Ag", 100, 50, 90.02, "B · M2 (0.02°)"),
    mk("Camera / screen", 100, -60, -90, "B · fringe camera", { width_mm: 6, height_mm: 6, nx: 200, ny: 200 }),
  ], 800, -300);
  // ---- C: Hg-lamp prism spectrometer ----
  const spec = place([
    mk("Mercury lamp (lines)", 0, 0, 0, "C · Hg lamp", { angular: { type: "uniform_cone", half_angle_deg: 6 } }),
    mk("Slit 0.2 × 10 mm", 20, 0, 0, "C · entrance slit", { hole: { type: "rect", width_mm: 0.3, height_mm: 10 } }),
    mk("Achromatic doublet f≈100 mm", 120, 0, 0, "C · collimator"),
    // beam centred on the input face (not on a corner), prism large enough for the 21 mm beam
    mk("Equilateral prism N-SF11", 190, -12.48, -30, "C · prism 50 mm", { leg_mm: 50, height_mm: 30 }),
    mk("Achromatic doublet f≈100 mm", 231.2, -77.2, -67.5, "C · camera lens"),
    mk("Camera / screen", 268.4, -167.5, -67.5, "C · spectrum camera", { width_mm: 24, height_mm: 8, nx: 480, ny: 80, wave: false }),
    // block for the ≈13 % specular reflection off the prism's input face (it would otherwise hit line A)
    mk("Beam dump (black Al)", 215, 52, 60, "C · prism-reflection block", { width_mm: 50, height_mm: 40, depth_mm: 10 }),
  ], 0, -250);
  // ---- D: 405 nm diode, cylindrical correction, transmission grating ----
  const diode = place([
    mk("Diode laser 405 nm (elliptical)", 0, 0, 0, "D · 405 nm diode"),
    mk("Cylindrical f≈100 mm", 80, 0, 0, "D · cylinder lens"),
    mk("Iris Ø5 mm", 120, 0, 0, "D · iris"),
    mk("Transmission grating 300 l/mm", 150, 0, 0, "D · grating"),
    mk("Camera / screen", 350, 0, 0, "D · order camera", { width_mm: 70, height_mm: 10, nx: 350, ny: 50, wave: false }),
    // the ±3, ±4 orders leave at up to 29° and would cross line A
    mk("Beam dump (black Al)", 362, 0, 0, "D · higher-order block", { width_mm: 240, height_mm: 30, depth_mm: 6 }),
  ], 0, 330);
  // ---- E: white light polarisation optics + calcite displacer ----
  const pol = place([
    mk("Collimated white beam", 0, 0, 0, "E · white beam"),
    mk("Linear polariser", 50, 0, 0, "E · polariser 45°", { axis_deg: 45 }),
    mk("Zero-order λ/4 @633 (quartz)", 90, 0, 0, "E · λ/4"),
    mk("Calcite beam displacer 10 mm", 140, 0, 0, "E · calcite displacer"),
    mk("Linear polariser", 190, 0, 0, "E · analyser 0°"),
    mk("Camera / screen", 260, 0, 0, "E · camera", { width_mm: 12, height_mm: 12, nx: 128, ny: 128, wave: false }),
  ], 0, 560);
  // ---- F: HeNe alignment beam: two folds, guard tube, power meter ----
  const align = place([
    mk("HeNe laser 632.8 nm", 0, 0, 0, "F · alignment HeNe"),
    mk("Flat mirror, protected Ag", 100, 0, fold(0, -90), "F · fold 1"),
    mk("Flat mirror, protected Ag", 100, -150, fold(-90, 0), "F · fold 2"),
    mk("Beam tube Ø25 × 200 mm", 130, -150, 0, "F · guard tube", { segments: [{ type: "straight", length_mm: 250 }] }),
    mk("Power meter 25 × 25 mm", 420, -150, 0, "F · power meter", { wave: false }),
  ], 800, 0);
  return {
    ambient: "Air", materials: [],
    // roulette for faint multi-bounce ghosts and wave optics only where coherence matters (fringe
    // camera, 532 nm focal spot) keep this table interactive; see README → Performance
    settings: { ...settings, rays_per_source: 100000, roulette_relative_power: 1e-4, record_rays: 64, max_display_segments: 80000, wave: { enabled: true, grid: 256, max_paths: 24, min_path_power: 1e-4, wavelengths: 0, realizations: 12, fill: 0 } },
    elements: [...yag, ...mich, ...spec, ...diode, ...pol, ...align],
  } as Scene;
}

export const EXAMPLES: { name: string; make: () => Scene }[] = [
  {
    name: "Q-switched Nd:YAG → BBO second harmonic",
    make: () => ({
      ambient: "Air", materials: [], settings: { ...settings, rays_per_source: 20000 },
      elements: [
        mk("Nd:YAG 1064 nm, 10 W", 0, 0, 0, "Nd:YAG 10 mJ / 10 ns", {
          power_w: 0.1, waist_mm: [1.5, 1.5], m2: [1.0, 1.0], polarization: { type: "linear", angle_deg: 90 },
          emission: { type: "pulsed", duration_s: 10e-9, rep_rate_hz: 10, shape: "gaussian" },
        }),
        mk("BBO SHG 1064→532 (type I)", 100, 0, 0, "BBO 4 mm", { lidt: { pulsed: { fluence_j_cm2: 5, pulse_s: 10e-9, wl_nm: 1064 } } }),
        mk("Camera / screen", 200, 0, 0, "Power meter", { width_mm: 10, height_mm: 10, nx: 128, ny: 128 }),
      ],
    }),
  },
  {
    name: "Beam expander + fold + dump",
    make: () => ({
      ambient: "Air", materials: [], settings,
      elements: [
        mk("Nd:YAG 1064 nm, 10 W", 0, 0, 0, "Nd:YAG"),
        mk("Plano-concave f≈−50 mm", 60, 0, 0, "L1 (f −50)"),
        mk("Plano-convex f≈100 mm", 110, 0, 0, "L2 (f 100)", { r1_mm: Infinity, r2_mm: -51.5 }),
        mk("Dielectric HR @1064, 45°", 200, 0, -45, "HR fold"),
        mk("Transparent probe plane", 200, 75, 90, "Probe"),
        mk("Beam dump (black Al)", 200, 150, 90, "Dump"),
      ],
    }),
  },
  {
    name: "Focusing + ghost analysis",
    make: () => ({
      ambient: "Air", materials: [], settings,
      elements: [
        mk("HeNe laser 632.8 nm", 0, 0, 0, "HeNe"),
        mk("Window / plate", 50, 0, 5, "Window (5° tilt)"),
        mk("Plano-convex f≈100 mm", 100, 0, 0, "L1"),
        mk("Camera / screen", 198.5, 0, 0, "Focal camera", { width_mm: 0.3, height_mm: 0.3, nx: 128, ny: 128 }),
      ],
    }),
  },
  {
    name: "Prism spectrometer (Hg lamp)",
    make: () => ({
      ambient: "Air", materials: [], settings: { ...settings, rays_per_source: 200000, record_rays: 400 },
      elements: [
        mk("Mercury lamp (lines)", 0, 0, 0, "Hg lamp", { angular: { type: "uniform_cone", half_angle_deg: 6 } }),
        mk("Slit 0.2 × 10 mm", 20, 0, 0, "Entrance slit", { hole: { type: "rect", width_mm: 0.3, height_mm: 10 } }),
        mk("Achromatic doublet f≈100 mm", 120, 0, 0, "Collimator"),
        mk("Equilateral prism N-SF11", 190, -12.48, -30, "Prism 50 mm", { leg_mm: 50, height_mm: 30 }),
        mk("Achromatic doublet f≈100 mm", 231.2, -77.2, -67.5, "Camera lens"),
        mk("Camera / screen", 268.4, -167.5, -67.5, "Spectrum camera", { width_mm: 24, height_mm: 8, nx: 480, ny: 80 }),
      ],
    }),
  },
  {
    name: "Polarisation: λ/4 + polariser",
    make: () => ({
      ambient: "Air", materials: [], settings,
      elements: [
        mk("HeNe laser 632.8 nm", 0, 0, 0, "HeNe"),
        mk("Zero-order λ/4 @633 (quartz)", 60, 0, 0, "QWP 45°"),
        mk("Transparent probe plane", 100, 0, 0, "Probe (circular)"),
        mk("Linear polariser", 140, 0, 0, "Polariser"),
        mk("Power meter 25 × 25 mm", 200, 0, 0, "Power meter"),
      ],
    }),
  },
  {
    name: "Keplerian expander, Q-switched (air breakdown)",
    make: () => ({
      ambient: "Air", materials: [], settings,
      elements: [
        mk("Nd:YAG Q-switched 10 ns", 0, 0, 0, "Nd:YAG 100 mJ, 10 ns"),
        mk("Plano-convex f≈100 mm", 60, 0, 0, "L1 (f≈50)", { r1_mm: 25.3 }),
        mk("Plano-convex f≈100 mm", 211, 0, 0, "L2 (f≈100)", { r1_mm: Infinity, r2_mm: -50.66 }),
        mk("Beam dump (black Al)", 400, 0, 0, "Dump"),
      ],
    }),
  },
  {
    name: "Michelson interferometer (fringes)",
    make: () => ({
      ambient: "Air", materials: [], settings: { ...settings, wave: { enabled: true, grid: 256, max_paths: 24, min_path_power: 1e-4, wavelengths: 0, realizations: 12, fill: 0 } },
      elements: [
        mk("HeNe laser 632.8 nm", 0, 0, 0, "HeNe", { waist_mm: [1.5, 1.5] }),
        mk("Cube beamsplitter 50:50", 100, 0, 0, "BS"),
        mk("Flat mirror, protected Ag", 150, 0, 0, "M1"),
        mk("Flat mirror, protected Ag", 100, 50, 90.02, "M2 (tilted 0.02°)"),
        mk("Camera / screen", 100, -60, -90, "Camera", { width_mm: 6, height_mm: 6, nx: 200, ny: 200 }),
      ],
    }),
  },
  {
    name: "Single-slit diffraction",
    make: () => ({
      ambient: "Air", materials: [], settings: { ...settings, wave: { enabled: true, grid: 512, max_paths: 8, min_path_power: 1e-4, wavelengths: 0, realizations: 12, fill: 0 } },
      elements: [
        mk("HeNe laser 632.8 nm", 0, 0, 0, "HeNe", { waist_mm: [2, 2] }),
        mk("Slit 0.2 × 10 mm", 50, 0, 0, "Slit 0.2 mm"),
        mk("Camera / screen", 1050, 0, 0, "Screen at 1 m", { width_mm: 24, height_mm: 4, nx: 600, ny: 50 }),
      ],
    }),
  },
  {
    name: "Stress test: full optical table (6 experiments)",
    make: stressTable,
  },
];
