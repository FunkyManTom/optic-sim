import type { Coating, Element, ElementKindData } from "./types";

let counter = 0;
export function newId(kind: string): string {
  counter += 1;
  return `${kind}-${Date.now().toString(36)}-${counter}`;
}

const NONE: Coating = { type: "none" };
const AR_MGF2_VIS: Coating = { type: "quarter_wave_ar", material: "MgF2 (film)", design_nm: 550 };
const PROTECTED_AG: Coating = { type: "metal", metal: "Silver", thickness_nm: 150, overcoat: { material: "SiO2 (film)", thickness_nm: 100 } };

export interface Preset {
  category: string;
  label: string;
  hint: string;
  make: () => ElementKindData;
}

export const PRESETS: Preset[] = [
  // ---- sources ----
  {
    category: "Sources", label: "HeNe laser 632.8 nm", hint: "1 mW, w₀ = 0.4 mm, M² = 1.0, linewidth 1.5 GHz",
    make: () => ({ kind: "laser_source", power_w: 1e-3, spectrum: { kind: "gaussian", center_nm: 632.816, fwhm_nm: 0.002 }, waist_mm: [0.4, 0.4], waist_z_mm: [0, 0], m2: [1.0, 1.0], polarization: { type: "linear", angle_deg: 0 } }),
  },
  {
    category: "Sources", label: "Nd:YAG 1064 nm, 10 W", hint: "w₀ = 1 mm, M² = 1.2",
    make: () => ({ kind: "laser_source", power_w: 10, spectrum: { kind: "gaussian", center_nm: 1064.0, fwhm_nm: 0.1 }, waist_mm: [1.0, 1.0], waist_z_mm: [0, 0], m2: [1.2, 1.2], polarization: { type: "linear", angle_deg: 0 } }),
  },
  {
    category: "Sources", label: "Nd:YAG Q-switched 10 ns", hint: "100 mJ @ 10 Hz (1 W avg), w₀ = 3 mm, M² = 1.5",
    make: () => ({ kind: "laser_source", power_w: 1, spectrum: { kind: "gaussian", center_nm: 1064.0, fwhm_nm: 0.05 }, waist_mm: [3, 3], waist_z_mm: [0, 0], m2: [1.5, 1.5], polarization: { type: "linear", angle_deg: 0 }, emission: { type: "pulsed", duration_s: 1e-8, rep_rate_hz: 10, shape: "gaussian" } }),
  },
  {
    category: "Sources", label: "Diode laser 405 nm (elliptical)", hint: "50 mW, astigmatic, M² 1.5 × 4",
    make: () => ({ kind: "laser_source", power_w: 0.05, spectrum: { kind: "gaussian", center_nm: 405, fwhm_nm: 1 }, waist_mm: [0.6, 0.25], waist_z_mm: [0, 0], m2: [1.5, 4.0], polarization: { type: "linear", angle_deg: 0 } }),
  },
  {
    category: "Sources", label: "Green LED 530 nm", hint: "Lambertian, 1 mm die, 100 mW",
    make: () => ({ kind: "extended_source", power_w: 0.1, spectrum: { kind: "gaussian", center_nm: 530, fwhm_nm: 30 }, emitter: { type: "rect", width_mm: 1, height_mm: 1 }, angular: { type: "lambertian", max_half_angle_deg: 90 }, polarization: { type: "unpolarized" } }),
  },
  {
    category: "Sources", label: "Halogen lamp (3200 K)", hint: "Blackbody 350–2500 nm, isotropic filament",
    make: () => ({ kind: "extended_source", power_w: 20, spectrum: { kind: "blackbody", temp_k: 3200, min_nm: 350, max_nm: 2500 }, emitter: { type: "sphere", radius_mm: 1.5 }, angular: { type: "lambertian", max_half_angle_deg: 90 }, polarization: { type: "unpolarized" } }),
  },
  {
    category: "Sources", label: "Mercury lamp (lines)", hint: "Hg visible lines, point-like, isotropic",
    make: () => ({
      kind: "extended_source", power_w: 1,
      spectrum: { kind: "lines", lines: [
        { wl_nm: 404.66, weight: 0.18, fwhm_nm: 0 }, { wl_nm: 435.83, weight: 0.35, fwhm_nm: 0 }, { wl_nm: 546.07, weight: 0.3, fwhm_nm: 0 },
        { wl_nm: 576.96, weight: 0.08, fwhm_nm: 0 }, { wl_nm: 579.07, weight: 0.09, fwhm_nm: 0 }] },
      emitter: { type: "point" }, angular: { type: "isotropic" }, polarization: { type: "unpolarized" },
    }),
  },
  {
    category: "Sources", label: "Collimated white beam", hint: "Top-hat Ø5 mm, 400–700 nm flat",
    make: () => ({ kind: "extended_source", power_w: 1, spectrum: { kind: "tabulated", wl_nm: [400, 700], power: [1, 1] }, emitter: { type: "disk", radius_mm: 2.5 }, angular: { type: "collimated" }, polarization: { type: "unpolarized" } }),
  },
  // ---- lenses ----
  {
    category: "Lenses", label: "Plano-convex f≈100 mm", hint: "N-BK7 Ø25.4, R = 51.5 mm, uncoated",
    make: () => ({ kind: "lens", diameter_mm: 25.4, center_thickness_mm: 3.6, material: "N-BK7", r1_mm: 51.5, r2_mm: Infinity, k1: 0, k2: 0, asph1: [], asph2: [], cylindrical: false, coating1: NONE, coating2: NONE }),
  },
  {
    category: "Lenses", label: "Bi-convex f≈50 mm", hint: "N-BK7 Ø25.4, MgF₂ AR",
    make: () => ({ kind: "lens", diameter_mm: 25.4, center_thickness_mm: 6.0, material: "N-BK7", r1_mm: 51.2, r2_mm: -51.2, k1: 0, k2: 0, asph1: [], asph2: [], cylindrical: false, coating1: AR_MGF2_VIS, coating2: AR_MGF2_VIS }),
  },
  {
    category: "Lenses", label: "Plano-concave f≈−50 mm", hint: "N-BK7 Ø25.4",
    make: () => ({ kind: "lens", diameter_mm: 25.4, center_thickness_mm: 3.0, material: "N-BK7", r1_mm: -25.8, r2_mm: Infinity, k1: 0, k2: 0, asph1: [], asph2: [], cylindrical: false, coating1: NONE, coating2: NONE }),
  },
  {
    category: "Lenses", label: "Cylindrical f≈100 mm", hint: "focuses in the vertical plane",
    make: () => ({ kind: "lens", diameter_mm: 25.4, center_thickness_mm: 4.0, material: "N-BK7", r1_mm: 51.5, r2_mm: Infinity, k1: 0, k2: 0, asph1: [], asph2: [], cylindrical: true, coating1: NONE, coating2: NONE }),
  },
  {
    category: "Lenses", label: "Achromatic doublet f≈100 mm", hint: "N-BK7 / N-SF5 cemented",
    make: () => ({ kind: "doublet", diameter_mm: 25.4, r1_mm: 62.75, r2_mm: -45.71, r3_mm: -128.23, t1_mm: 4.0, t2_mm: 2.5, material1: "N-BK7", material2: "N-SF5", coating1: AR_MGF2_VIS, coating3: AR_MGF2_VIS }),
  },
  {
    category: "Lenses", label: "Window / plate", hint: "Fused silica Ø25.4 × 3 mm",
    make: () => ({ kind: "lens", diameter_mm: 25.4, center_thickness_mm: 3.0, material: "Fused Silica", r1_mm: Infinity, r2_mm: Infinity, k1: 0, k2: 0, asph1: [], asph2: [], cylindrical: false, coating1: NONE, coating2: NONE }),
  },
  // ---- mirrors / splitters ----
  {
    category: "Mirrors & splitters", label: "Flat mirror, protected Ag", hint: "Ø25.4, rotate to fold (front = arrow side)",
    make: () => ({ kind: "mirror", diameter_mm: 25.4, thickness_mm: 6, substrate: "N-BK7", radius_mm: Infinity, conic: 0, decenter_mm: [0, 0], coating: PROTECTED_AG, back_coating: NONE }),
  },
  {
    category: "Mirrors & splitters", label: "Dielectric HR @1064, 45°", hint: "(HL)^12 H Ta₂O₅/SiO₂",
    make: () => ({ kind: "mirror", diameter_mm: 25.4, thickness_mm: 6, substrate: "Fused Silica", radius_mm: Infinity, conic: 0, decenter_mm: [0, 0], coating: { type: "stack", formula: "(HL)^12 H", design_nm: 1064, high: "Ta2O5 (film)", low: "SiO2 (film)", aoi_deg: 45 }, back_coating: NONE }),
  },
  {
    category: "Mirrors & splitters", label: "Concave mirror f = 100 mm", hint: "R = −200 mm, Al",
    make: () => ({ kind: "mirror", diameter_mm: 25.4, thickness_mm: 8, substrate: "N-BK7", radius_mm: -200, conic: 0, decenter_mm: [0, 0], coating: { type: "metal", metal: "Aluminium", thickness_nm: 150 }, back_coating: NONE }),
  },
  {
    category: "Mirrors & splitters", label: "Off-axis parabola 90°", hint: "parent f = 50.8 mm, decentred 101.6 mm, Au",
    make: () => ({ kind: "mirror", diameter_mm: 25.4, thickness_mm: 10, substrate: "Aluminium", radius_mm: -101.6, conic: -1, decenter_mm: [101.6, 0], coating: { type: "metal", metal: "Gold", thickness_nm: 200 }, back_coating: NONE }),
  },
  {
    category: "Mirrors & splitters", label: "Plate beamsplitter 50:50", hint: "idealised 50 % coating, AR back",
    make: () => ({ kind: "mirror", diameter_mm: 25.4, thickness_mm: 3, substrate: "N-BK7", radius_mm: Infinity, conic: 0, decenter_mm: [0, 0], coating: { type: "ideal", reflectance: 0.5, absorptance: 0 }, back_coating: AR_MGF2_VIS }),
  },
  {
    category: "Mirrors & splitters", label: "Cube beamsplitter 50:50", hint: "12.7 mm N-BK7, idealised coating",
    make: () => ({ kind: "beamsplitter_cube", size_mm: 12.7, material: "N-BK7", coating: { type: "ideal", reflectance: 0.5, absorptance: 0 }, face_coating: AR_MGF2_VIS }),
  },
  // ---- dispersive / polarisation ----
  {
    category: "Dispersion & polarisation", label: "Equilateral prism N-SF11", hint: "25 mm legs",
    make: () => ({ kind: "prism", apex_angle_deg: 60, leg_mm: 25, height_mm: 25, material: "N-SF11", coating: NONE }),
  },
  {
    category: "Dispersion & polarisation", label: "Right-angle prism N-BK7", hint: "TIR fold",
    make: () => ({ kind: "prism", apex_angle_deg: 90, leg_mm: 20, height_mm: 20, material: "N-BK7", coating: NONE }),
  },
  {
    category: "Dispersion & polarisation", label: "Reflective grating 600 l/mm", hint: "blazed 500 nm (scalar model), Al ≈ 0.9",
    make: () => ({ kind: "grating", width_mm: 25, height_mm: 25, lines_per_mm: 600, reflective: true, model: { type: "blazed", blaze_nm: 500, max_order: 3 }, efficiency_scale: 0.9 }),
  },
  {
    category: "Dispersion & polarisation", label: "Transmission grating 300 l/mm", hint: "sinusoidal 600 nm deep",
    make: () => ({ kind: "grating", width_mm: 25, height_mm: 25, lines_per_mm: 300, reflective: false, model: { type: "sinusoidal", depth_nm: 600, max_order: 4 }, efficiency_scale: 1 }),
  },
  {
    category: "Dispersion & polarisation", label: "Zero-order λ/4 @633 (quartz)", hint: "axis 45°",
    make: () => ({ kind: "waveplate", diameter_mm: 12.7, thickness_mm: 0.017387, material: "Crystal Quartz", axis_deg: 45, coating: NONE }),
  },
  {
    category: "Dispersion & polarisation", label: "Zero-order λ/2 @633 (quartz)", hint: "axis 22.5°",
    make: () => ({ kind: "waveplate", diameter_mm: 12.7, thickness_mm: 0.034774, material: "Crystal Quartz", axis_deg: 22.5, coating: NONE }),
  },
  {
    category: "Dispersion & polarisation", label: "Linear polariser", hint: "T = 0.85, ER 10⁴",
    make: () => ({ kind: "polarizer", diameter_mm: 25, axis_deg: 0, transmission: 0.85, extinction_ratio: 1e4 }),
  },
  // ---- crystals: walk-off and frequency conversion ----
  {
    category: "Nonlinear & crystals", label: "Calcite beam displacer 10 mm", hint: "axis 45° in the horizontal plane, ≈1.1 mm e-ray offset",
    make: () => ({ kind: "beam_displacer", width_mm: 10, height_mm: 10, length_mm: 10, material: "Calcite", axis_deg: 45, coating: NONE }),
  },
  {
    category: "Nonlinear & crystals", label: "BBO SHG 1064→532 (type I)", hint: "θ = 22.8°, 4 mm; input polarisation ⟂ axis plane (vertical)",
    make: () => ({ kind: "nonlinear_crystal", width_mm: 6, height_mm: 6, length_mm: 4, material: "BBO", theta_deg: 22.786, axis_azimuth_deg: 0, phi_deg: 90, process: "shg_i", d_eff_pm_v: null, coating: NONE, grid: 128 }),
  },
  {
    category: "Nonlinear & crystals", label: "BBO SHG 532→266 (type I)", hint: "θ = 47.6°, 4 mm",
    make: () => ({ kind: "nonlinear_crystal", width_mm: 6, height_mm: 6, length_mm: 4, material: "BBO", theta_deg: 47.647, axis_azimuth_deg: 0, phi_deg: 90, process: "shg_i", d_eff_pm_v: null, coating: NONE, grid: 128 }),
  },
  {
    category: "Nonlinear & crystals", label: "BBO THG 1064+532→355 (type II)", hint: "θ = 38.6°, φ = 0° (type II d_eff ∝ cos 3φ); e(1064) + o(532)",
    make: () => ({ kind: "nonlinear_crystal", width_mm: 6, height_mm: 6, length_mm: 6, material: "BBO", theta_deg: 38.597, axis_azimuth_deg: 90, phi_deg: 0, process: "sfg_ii", d_eff_pm_v: null, coating: NONE, grid: 128 }),
  },
  {
    category: "Nonlinear & crystals", label: "KDP SHG 1064→532 (type I)", hint: "θ = 41.2°, 10 mm",
    make: () => ({ kind: "nonlinear_crystal", width_mm: 10, height_mm: 10, length_mm: 10, material: "KDP", theta_deg: 41.216, axis_azimuth_deg: 0, phi_deg: 45, process: "shg_i", d_eff_pm_v: null, coating: NONE, grid: 128 }),
  },
  // ---- stops / detection ----
  {
    category: "Stops & detection", label: "Iris Ø5 mm", hint: "perfect absorber blade",
    make: () => ({ kind: "aperture", outer_mm: 50, hole: { type: "circle", diameter_mm: 5 } }),
  },
  {
    category: "Stops & detection", label: "Slit 0.2 × 10 mm", hint: "",
    make: () => ({ kind: "aperture", outer_mm: 50, hole: { type: "rect", width_mm: 0.2, height_mm: 10 } }),
  },
  {
    category: "Stops & detection", label: "Beam dump (black Al)", hint: "perfect absorber + thermal model",
    make: () => ({ kind: "beam_dump", width_mm: 40, height_mm: 40, depth_mm: 20, thermal_material: "Aluminium 6061, black anodised", convection_w_m2k: 10, ambient_c: 22, duration_s: 600 }),
  },
  {
    category: "Stops & detection", label: "Beam tube Ø25 × 200 mm", hint: "straight guard, 2 mm wall, absorbing",
    make: () => ({ kind: "beam_tube", inner_diameter_mm: 25, wall_mm: 2, segments: [{ type: "straight", length_mm: 200 }] }),
  },
  {
    category: "Stops & detection", label: "Beam tube, mitred 90° elbow", hint: "Ø25, 100 mm → corner → 100 mm; place a fold mirror at the corner (pose shown in the inspector)",
    make: () => ({ kind: "beam_tube", inner_diameter_mm: 25, wall_mm: 2, segments: [{ type: "straight", length_mm: 100 }, { type: "bend", radius_mm: 0, angle_deg: 90, toward_deg: 0 }, { type: "straight", length_mm: 100 }] }),
  },
  {
    category: "Stops & detection", label: "Beam tube, smooth 90° bend", hint: "Ø25, R 60 bend; light does not follow a bend — it is caught on the wall",
    make: () => ({ kind: "beam_tube", inner_diameter_mm: 25, wall_mm: 2, segments: [{ type: "straight", length_mm: 100 }, { type: "bend", radius_mm: 60, angle_deg: 90, toward_deg: 0 }, { type: "straight", length_mm: 100 }] }),
  },
  {
    category: "Stops & detection", label: "Camera / screen", hint: "10 × 10 mm, 256²",
    make: () => ({ kind: "detector", width_mm: 10, height_mm: 10, nx: 256, ny: 256, transparent: false }),
  },
  {
    category: "Stops & detection", label: "Power meter 25 × 25 mm", hint: "",
    make: () => ({ kind: "detector", width_mm: 25, height_mm: 25, nx: 64, ny: 64, transparent: false }),
  },
  {
    category: "Stops & detection", label: "Transparent probe plane", hint: "records without blocking",
    make: () => ({ kind: "detector", width_mm: 20, height_mm: 20, nx: 128, ny: 128, transparent: true }),
  },
];

export const KIND_LABEL: Record<string, string> = {
  laser_source: "Laser",
  extended_source: "Extended source",
  lens: "Lens",
  doublet: "Doublet",
  mirror: "Mirror",
  prism: "Prism",
  beamsplitter_cube: "Cube splitter",
  grating: "Grating",
  waveplate: "Waveplate",
  polarizer: "Polariser",
  aperture: "Aperture",
  beam_dump: "Beam dump",
  beam_tube: "Beam tube",
  detector: "Detector",
  assembly: "Imported part",
  beam_displacer: "Beam displacer",
  nonlinear_crystal: "Nonlinear crystal",
};

export function instantiate(p: Preset, position: [number, number, number], yaw = 0): Element {
  const data = p.make();
  return { id: newId(data.kind), name: p.label, enabled: true, position, yaw, pitch: 0, roll: 0, ...data } as Element;
}
