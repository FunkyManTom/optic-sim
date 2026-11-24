// Scene schema — mirrors engine/src/scene.rs (serde JSON).

export type Spectrum =
  | { kind: "monochromatic"; wl_nm: number }
  | { kind: "gaussian"; center_nm: number; fwhm_nm: number }
  | { kind: "lorentzian"; center_nm: number; fwhm_nm: number }
  | { kind: "blackbody"; temp_k: number; min_nm: number; max_nm: number }
  | { kind: "lines"; lines: { wl_nm: number; weight: number; fwhm_nm: number }[] }
  | { kind: "tabulated"; wl_nm: number[]; power: number[] };

export type Polarization =
  | { type: "unpolarized" }
  | { type: "linear"; angle_deg: number }
  | { type: "circular"; right: boolean }
  | { type: "jones"; j: [number, number, number, number] };

export type Emitter =
  | { type: "point" }
  | { type: "disk"; radius_mm: number }
  | { type: "rect"; width_mm: number; height_mm: number }
  | { type: "sphere"; radius_mm: number }
  | { type: "gaussian"; w_mm: number };

export type Angular =
  | { type: "lambertian"; max_half_angle_deg: number }
  | { type: "uniform_cone"; half_angle_deg: number }
  | { type: "gaussian"; half_angle_deg: number }
  | { type: "isotropic" }
  | { type: "collimated" };

export interface LayerSpec {
  material: string;
  thickness_nm: number;
}

export type Coating =
  | { type: "none" }
  | { type: "layers"; layers: LayerSpec[] }
  | { type: "stack"; formula: string; design_nm: number; high: string; low: string; mid?: string | null; aoi_deg: number }
  | { type: "quarter_wave_ar"; material: string; design_nm: number }
  | { type: "metal"; metal: string; thickness_nm: number; overcoat?: LayerSpec | null }
  | { type: "ideal"; reflectance: number; absorptance: number }
  | ({ type: "tabulated" } & TabulatedCoating);

export interface CoatingCurve { aoi_deg: number; pol: "unpolarized" | "s" | "p"; wl_nm: number[]; r: number[]; t?: number[] | null }
export interface TabulatedCoating { name: string; source: string; kind: "dielectric" | "metal"; curves: CoatingCurve[]; n_eff?: [number, number] | null; fresnel_metal?: string | null }
/** Library entry from GET /api/coatings. */
export interface CoatingInfo { id: string; label: string; kind: "dielectric" | "metal"; aoi_range_deg: [number, number]; wl_range_nm: [number, number]; n_eff: [number, number]; n_eff_origin: [string, string]; n_eff_note: [string | null, string | null]; source: string }
export interface CoatingLibrary { dir: string; coatings: CoatingInfo[]; missing: { file: string; label: string; url: string }[]; errors: string[]; failed?: string[] }

export type GratingModel =
  | { type: "table"; orders: [number, number][] }
  | { type: "sinusoidal"; depth_nm: number; max_order: number }
  | { type: "blazed"; blaze_nm: number; max_order: number };

export type Emission =
  | { type: "cw" }
  | { type: "pulsed"; duration_s: number; rep_rate_hz: number; shape?: "gaussian" | "sech2" | "square"; single_longitudinal_mode?: boolean };

export interface Qbfs { norm_radius: number; coeffs: number[] }

export interface StackSurface {
  z_mm: number;
  radius_mm: number;
  conic: number;
  asph: number[];
  odd_asph?: number[];
  qbfs?: Qbfs | null;
  semi_diameter_mm: number;
  clear_semi_diameter_mm?: number | null;
  material_after: string | null;
  coating: Coating;
  mirror: boolean;
  comment: string;
}

export interface MeshSpec {
  name: string;
  role: "absorber" | "display";
  material: string;
  positions: number[];
  indices: number[];
}

export type TubeSegment = { type: "straight"; length_mm: number } | { type: "bend"; radius_mm: number; angle_deg: number; toward_deg: number };
export interface TubeResult { id: string; name: string; length_mm: number; absorbed_w: number; absorbed_fraction: number; strike_mm: [number, number] | null; peak_irradiance_w_cm2: number; peak_at_mm: number; bin_mm: number; profile_w_per_mm: number[] }
export type Hole = { type: "circle"; diameter_mm: number } | { type: "rect"; width_mm: number; height_mm: number };

export interface Thermal {
  density: number;
  heat_capacity: number;
  conductivity: number;
  emissivity: number;
  max_temp_c?: number | null;
}

export interface Lidt {
  pulsed?: { fluence_j_cm2: number; pulse_s: number; wl_nm: number } | null;
  cw?: { w_per_cm: number; wl_nm: number } | null;
  bulk?: BulkLidt | null;
}

/** Bulk damage threshold as peak irradiance (engine material.rs BulkLidt). */
export interface BulkLidt { intensity_w_cm2: number; pulse_s: number; wl_nm: number; slm?: boolean; source?: string }

interface Base {
  lidt?: Lidt | null;
  id: string;
  name: string;
  enabled: boolean;
  position: [number, number, number];
  yaw: number;
  pitch: number;
  roll: number;
}

export type ElementKindData =
  | { kind: "laser_source"; power_w: number; spectrum: Spectrum; waist_mm: [number, number]; waist_z_mm: [number, number]; m2: [number, number]; polarization: Polarization; rays?: number | null; emission?: Emission }
  | { kind: "extended_source"; power_w: number; spectrum: Spectrum; emitter: Emitter; angular: Angular; polarization: Polarization; rays?: number | null }
  | { kind: "lens"; diameter_mm: number; center_thickness_mm: number; material: string; r1_mm: number; r2_mm: number; k1: number; k2: number; asph1: number[]; asph2: number[]; cylindrical: boolean; coating1: Coating; coating2: Coating }
  | { kind: "doublet"; diameter_mm: number; r1_mm: number; r2_mm: number; r3_mm: number; t1_mm: number; t2_mm: number; material1: string; material2: string; coating1: Coating; coating3: Coating }
  | { kind: "mirror"; diameter_mm: number; thickness_mm: number; substrate: string; radius_mm: number; conic: number; decenter_mm: [number, number]; coating: Coating; back_coating: Coating }
  | { kind: "prism"; apex_angle_deg: number; leg_mm: number; height_mm: number; material: string; coating: Coating }
  | { kind: "beamsplitter_cube"; size_mm: number; material: string; coating: Coating; face_coating: Coating }
  | { kind: "grating"; width_mm: number; height_mm: number; lines_per_mm: number; reflective: boolean; model: GratingModel; efficiency_scale: number }
  | { kind: "waveplate"; diameter_mm: number; thickness_mm: number; material: string; axis_deg: number; coating: Coating }
  | { kind: "polarizer"; diameter_mm: number; axis_deg: number; transmission: number; extinction_ratio: number }
  | { kind: "aperture"; outer_mm: number; hole: Hole }
  | { kind: "beam_tube"; inner_diameter_mm: number; wall_mm: number; segments: TubeSegment[]; tolerance_mm?: number }
  | { kind: "beam_dump"; width_mm: number; height_mm: number; depth_mm: number; thermal_material: string; thermal?: Thermal | null; convection_w_m2k: number; ambient_c: number; duration_s: number }
  | { kind: "detector"; width_mm: number; height_mm: number; nx: number; ny: number; transparent: boolean; wave?: boolean }
  | { kind: "beam_displacer"; width_mm: number; height_mm: number; length_mm: number; material: string; axis_deg: number; coating: Coating }
  | { kind: "nonlinear_crystal"; width_mm: number; height_mm: number; length_mm: number; material: string; theta_deg: number; axis_azimuth_deg: number; phi_deg: number; process: "shg_i" | "shg_ii" | "sfg_i" | "sfg_ii"; d_eff_pm_v?: number | null; coating: Coating; grid: number }
  | { kind: "assembly"; part_number: string; description: string; surfaces: StackSurface[]; meshes: MeshSpec[]; notes: string[] };

export type Element = Base & ElementKindData;
export type Kind = ElementKindData["kind"];

export interface Settings {
  rays_per_source: number;
  mode: "split" | "monte_carlo";
  min_relative_power: number;
  roulette_relative_power?: number;
  max_depth: number;
  seed: number;
  record_rays: number;
  max_display_segments: number;
  caustic_step_mm: number;
  wave?: WaveSettings;
  breakdown?: { likely_w_cm2: number; caution_w_cm2: number } | null;
  max_seconds?: number;
  ghost?: GhostSettings;
}

export interface GhostSettings { min_power: number; max_paths: number }
export const DEFAULT_GHOST: GhostSettings = { min_power: 1e-4, max_paths: 64 };

export interface WaveSettings {
  enabled: boolean;
  grid: number;
  max_paths: number;
  min_path_power: number;
  wavelengths: number;
  realizations: number;
  fill: number;
}

export const DEFAULT_WAVE: WaveSettings = { enabled: true, grid: 256, max_paths: 24, min_path_power: 1e-4, wavelengths: 0, realizations: 12, fill: 0 };

export interface Scene {
  ambient: string;
  materials: unknown[];
  elements: Element[];
  settings: Settings;
}

// ---- results (engine/src/results.rs) ----
export interface CausticSample { s: number; pos: [number, number, number]; wx: number; wy: number; w_major: number; w_minor: number; intensity_w_cm2: number }
export interface Breakdown { peak_power_w: number; max_intensity_w_cm2: number; max_at_s: number; max_at_pos: [number, number, number]; likely_w_cm2: number; caution_w_cm2: number; level: "ok" | "caution" | "likely"; self_focusing_power_w: number; note: string }
export interface Waist { s: number; pos: [number, number, number]; axis: string; w0_mm: number; rayleigh_mm: number; medium: string }
export interface SurfaceBeam { s: number; surface: string; element_id: string; wx: number; wy: number; branch: string; power_in?: number; aoi_air_deg?: number | null }
export interface Caustic { source_id: string; wavelength_nm: number; samples: CausticSample[]; waists: Waist[]; surfaces: SurfaceBeam[]; path_points: [number, number, number][]; terminated_by: string; peak_power_w: number; breakdown: Breakdown | null }

export interface DetectorResult {
  id: string; name: string; power_w: number; fraction: number; hits: number; width_mm: number; height_mm: number; nx: number; ny: number;
  irradiance: number[]; peak_irradiance_w_mm2: number; centroid_mm: [number, number]; w_2sigma_mm: [number, number];
  power_by_order: [number, number, number, number]; power_by_source: number[]; spectrum_nm: [number, number]; spectrum: number[];
  stokes: [number, number, number]; dop: number;
}

export interface ThermalResult {
  id: string; material: string; absorbed_w: number; mass_kg: number; heat_capacity_j_per_k: number; steady_state_c: number;
  time_constant_s: number; end_temp_c: number; spot_radius_mm: number; spot_rise_k: number; peak_estimate_c: number; biot: number;
  max_temp_c: number | null; warnings: string[]; curve: [number, number][];
}

export interface SimResult {
  sources: { id: string; power_w: number; rays: number; mean_wavelength_nm: number; coherence_length_mm: number | null; generated_by?: string | null }[];
  elements: { id: string; name: string; absorbed_w: number; absorbed_fraction: number }[];
  detectors: DetectorResult[];
  thermal: ThermalResult[];
  tubes?: TubeResult[];
  caustics: Caustic[];
  accounting: { launched_w: number; absorbed_w: number; detected_w: number; escaped_w: number; below_threshold_w: number; roulette_w?: number; max_depth_w: number; unaccounted_w: number; converted_w?: number; generated_w?: number };
  segments: number[][];
  stats: { rays_traced: number; segments_traced: number; elapsed_ms: number; threads: number; medium_mismatches: number; phases_ms?: [string, number][] };
  warnings: string[];
  wave: WaveReport;
  safety?: SafetyReport;
  conversions?: ConversionReport[];
  paraxial?: ElementParaxial[];
}

/** Paraxial focal data of one element (engine paraxial.rs), per local axis [x, y]. */
export interface ElementParaxial { id: string; wavelength_nm: number; efl_mm: [number | null, number | null]; bfl_mm: [number | null, number | null]; ffl_mm: [number | null, number | null]; back_focus: [[number, number, number] | null, [number, number, number] | null]; front_focus: [[number, number, number] | null, [number, number, number] | null] }

export interface DamageCheck { source_id: string; element_id: string; surface: string; kind: string; value: number; threshold: number; unit: string; ratio: number; level: string; note: string }
export interface BIntegral { source_id: string; peak_power_w: number; total_rad: number; contributions: [string, number][]; self_focusing: [string, number][]; level: string }
export interface ThermalLens { element_id: string; heat_w: number; beam_radius_mm: number; focal_length_mm: number | null; opd_waves: number | null; level: string; note: string }
export interface GhostFocus { source_id: string; path: string; main_beam: boolean; power_fraction: number; pos: [number, number, number]; medium: string; element_id: string | null; is_focus: boolean; w_major_mm: number; w_minor_mm: number; intensity_w_cm2: number; fluence_j_cm2: number | null; threshold_w_cm2: number | null; ratio: number | null; level: string; note: string; path_points: [number, number, number][] }
export interface GhostReport { foci: GhostFocus[]; damage: DamageCheck[]; paths_analysed: number; paths_found: number; truncated: boolean; min_power: number; warnings: string[] }
export interface SafetyReport { damage: DamageCheck[]; b_integral: BIntegral[]; thermal_lens: ThermalLens[]; ghosts?: GhostReport; warnings: string[] }

export interface ConversionReport {
  crystal_id: string; process: string; inputs: string[]; input_wavelengths_nm: number[]; output_source_id: string; output_wavelength_nm: number;
  input_avg_power_w: number; output_avg_power_w: number; efficiency: number; theta_deg: number; delta_k_l_rad: number; d_eff_pm_v: number;
  walkoff_mrad: number; acceptance_nm: number; output_w0_mm: number[]; output_m2: number[]; output_pulse_s: number | null; notes: string[];
}

// ---- design workflow (engine/src/design.rs) ----
export type Quantity =
  | { quantity: "detector_fraction"; detector: string }
  | { quantity: "detector_radius"; detector: string }
  | { quantity: "detector_centroid"; detector: string; axis: number }
  | { quantity: "beam_radius"; element: string; source?: string | null }
  | { quantity: "divergence"; element: string; source?: string | null }
  | { quantity: "waist_radius"; element: string; source?: string | null }
  | { quantity: "waist_distance"; element: string; source?: string | null }
  | { quantity: "absorbed_fraction"; element: string }
  | { quantity: "conversion_efficiency"; element: string };
export type Goal = Quantity & { mode: "target" | "at_most" | "at_least" | "minimize" | "maximize"; value: number; scale?: number | null; weight: number; label?: string };
export interface DesignVariable { path: string; min: number; max: number; label?: string }
export interface Tolerance { path: string; delta: number; distribution: "uniform" | "normal"; label?: string }
export interface GoalValue { label: string; value: number | null; residual: number | null; pass: boolean }
export interface Evaluation { merit: number; goals: GoalValue[]; error: string | null }
export interface OptimizeResult { variables: [string, number, number][]; start: Evaluation; best: Evaluation; history: number[]; evaluations: number; stopped: string; scene: unknown }
export interface ToleranceResult {
  nominal: Evaluation;
  sensitivities: { path: string; label: string; delta: number; minus: (number | null)[]; plus: (number | null)[]; d_merit: number }[];
  stats: { label: string; nominal: number | null; mean: number; std: number; p5: number | null; p50: number | null; p95: number | null; yield_fraction: number }[];
  yield_fraction: number; trials: (number | null)[][]; stopped: string;
}

export interface WaveDetector { id: string; irradiance: number[]; power_w: number; peak_irradiance_w_mm2: number; centroid_mm: [number, number]; w_2sigma_mm: [number, number]; paths: number }
export interface WaveReport { detectors: WaveDetector[]; paths: { source_id: string; description: string; power_fraction: number }[]; wavelength_samples: number; realizations: number; grid: number; elapsed_ms: number; warnings: string[] }

export interface MaterialInfo { name: string; category: string; source: string; range_um: [number, number] | null; birefringent: boolean; has_thermal: boolean }
export interface ThermalMaterialInfo { name: string; thermal: Thermal; source: string }
