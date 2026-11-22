import type { Scene } from "./types";
import { PRESETS, instantiate } from "./presets";

const settings = { rays_per_source: 100000, mode: "split" as const, min_relative_power: 1e-5, max_depth: 64, seed: 1, record_rays: 48, max_display_segments: 60000, caustic_step_mm: 1 };
const P = (label: string) => PRESETS.find((p) => p.label === label)!;

function mk(label: string, x: number, y: number, yaw = 0, name?: string, patch: Record<string, unknown> = {}) {
  const e = instantiate(P(label), [x, y, 0], yaw);
  if (name) e.name = name;
  return Object.assign(e, patch);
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
        mk("Equilateral prism N-SF11", 190, 0, -30, "Prism"),
        mk("Achromatic doublet f≈100 mm", 216.8, -64.7, -67.5, "Camera lens"),
        mk("Camera / screen", 254, -155, -67.5, "Spectrum camera", { width_mm: 24, height_mm: 8, nx: 480, ny: 80 }),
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
];
