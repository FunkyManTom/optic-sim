//! Scene description: the JSON document exchanged with the UI.
//! Units: mm, degrees, nm (wavelengths), W, s, °C.

use crate::material::{Material, Thermal};
use crate::spectrum::Spectrum;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scene {
    #[serde(default = "default_ambient")]
    pub ambient: String,
    /// User-defined materials (override catalogue entries of the same name).
    #[serde(default)]
    pub materials: Vec<Material>,
    pub elements: Vec<ElementSpec>,
    #[serde(default)]
    pub settings: Settings,
}

fn default_ambient() -> String {
    "Air".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TraceMode {
    /// Every interface spawns reflected + transmitted children (ghost analysis).
    Split,
    /// One child chosen with probability ∝ power; unbiased, fast, noisier for ghosts.
    MonteCarlo,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub rays_per_source: usize,
    pub mode: TraceMode,
    /// Rays whose power drops below this fraction of their launch power are terminated
    /// (the dropped power is reported explicitly).
    pub min_relative_power: f64,
    /// Split mode: branches weaker than this (relative to the launched ray) are continued by
    /// Russian roulette — kept with probability P/P_cut at power P_cut — instead of all being
    /// traced. Unbiased; bounds the combinatorial growth of faint multi-bounce ghosts. 0 = off.
    pub roulette_relative_power: f64,
    pub max_depth: u32,
    pub seed: u64,
    /// Number of launched rays per source whose full path tree is returned for display.
    pub record_rays: usize,
    /// Maximum number of segments returned for display.
    pub max_display_segments: usize,
    /// Path-length step (mm) for sampling the Gaussian beam caustic.
    pub caustic_step_mm: f64,
    pub wave: WaveSettings,
    /// Override of the air-breakdown intensity thresholds (W/cm²) used for warnings.
    pub breakdown: Option<BreakdownOverride>,
    /// Wall-clock limit for one simulation (s); the server stops longer runs.
    pub max_seconds: f64,
    pub ghost: GhostSettings,
}

/// Ghost-focus safety analysis: every laser beam path (reflection/transmission branches,
/// grating orders) carrying at least `min_power` of the source power is followed, at most the
/// `max_paths` strongest, and checked for air breakdown, bulk damage and surface LIDT.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GhostSettings {
    pub min_power: f64,
    pub max_paths: usize,
}

impl Default for GhostSettings {
    fn default() -> Self {
        GhostSettings { min_power: 1e-4, max_paths: 64 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct WaveSettings {
    /// Run physical-optics (coherent field) propagation for laser sources.
    pub enabled: bool,
    /// Field grid size N (N×N samples, power of two recommended).
    pub grid: usize,
    /// Maximum number of beam paths (branches of the ray tree) propagated per source.
    pub max_paths: usize,
    /// Paths carrying less than this fraction of the source power are ignored.
    pub min_path_power: f64,
    /// Wavelength samples for temporal coherence (0 = automatic from path-length differences).
    pub wavelengths: usize,
    /// Random-tilt realisations used to represent partial spatial coherence (M² > 1).
    pub realizations: usize,
    /// Initial grid width in units of the beam's 1/e² diameter (0 = automatic, √(πN)/2).
    pub fill: f64,
}

impl Default for WaveSettings {
    fn default() -> Self {
        WaveSettings { enabled: true, grid: 256, max_paths: 24, min_path_power: 1e-4, wavelengths: 0, realizations: 12, fill: 0.0 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BreakdownOverride {
    pub likely_w_cm2: f64,
    pub caution_w_cm2: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            rays_per_source: 200_000,
            mode: TraceMode::Split,
            min_relative_power: 1e-5,
            roulette_relative_power: 0.0,
            max_depth: 64,
            seed: 1,
            record_rays: 64,
            max_display_segments: 60_000,
            caustic_step_mm: 1.0,
            wave: WaveSettings::default(),
            breakdown: None,
            max_seconds: 60.0,
            ghost: GhostSettings::default(),
        }
    }
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ElementSpec {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// World position of the element origin (mm). Table plane is X/Y, Z is up.
    pub position: [f64; 3],
    /// Rotation about world Z (deg). 0 → optical axis along +X.
    #[serde(default)]
    pub yaw: f64,
    /// Tilt of the optical axis out of the table plane (deg, + = upward).
    #[serde(default)]
    pub pitch: f64,
    /// Rotation about the element's own optical axis (deg).
    #[serde(default)]
    pub roll: f64,
    /// Laser-induced damage threshold of this element (datasheet values).
    #[serde(default)]
    pub lidt: Option<Lidt>,
    #[serde(flatten)]
    pub kind: ElementKind,
}

/// Datasheet LIDT. Thorlabs convention: pulsed as peak fluence (J/cm²) at a reference pulse
/// length and wavelength; CW as linear power density (W/cm = power / 1/e² beam diameter).
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Lidt {
    #[serde(default)]
    pub pulsed: Option<PulsedLidt>,
    #[serde(default)]
    pub cw: Option<CwLidt>,
    /// Bulk (internal) damage threshold; overrides the material's published value.
    #[serde(default)]
    pub bulk: Option<crate::material::BulkLidt>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PulsedLidt {
    pub fluence_j_cm2: f64,
    pub pulse_s: f64,
    pub wl_nm: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CwLidt {
    pub w_per_cm: f64,
    pub wl_nm: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Polarization {
    /// Incoherent sum of two orthogonal states (traced as ray pairs).
    Unpolarized,
    /// Linear at `angle_deg` from the element's local x axis (horizontal on the table).
    Linear { angle_deg: f64 },
    /// Circular; `right` = clockwise as seen by the receiver looking at the source
    /// (Born & Wolf convention), Jones (1, −i)/√2 with e^{−iωt}.
    Circular { right: bool },
    /// General Jones vector in local (x, y): [re_x, im_x, re_y, im_y].
    Jones { j: [f64; 4] },
}

impl Default for Polarization {
    fn default() -> Self {
        Polarization::Unpolarized
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Emission {
    #[default]
    Cw,
    Pulsed {
        /// Pulse duration, FWHM of the intensity envelope (s).
        duration_s: f64,
        rep_rate_hz: f64,
        #[serde(default)]
        shape: PulseShape,
        /// Single longitudinal mode (injection-seeded). Unseeded multimode Q-switched lasers
        /// have mode-beating intensity spikes that lower bulk damage thresholds ≈ 4×
        /// (Smith & Do, Appl. Opt. 47, 4812 (2008)).
        #[serde(default)]
        single_longitudinal_mode: bool,
    },
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PulseShape {
    #[default]
    Gaussian,
    Sech2,
    Square,
}

impl Emission {
    /// Peak power for a given average power.
    pub fn peak_power(&self, avg_w: f64) -> f64 {
        match self {
            Emission::Cw => avg_w,
            Emission::Pulsed { duration_s, rep_rate_hz, shape, .. } => {
                let e = avg_w / rep_rate_hz.max(1e-30);
                // P_peak = k·E/τ_FWHM: Gaussian k = 2√(ln2/π) ≈ 0.9394, sech² k = 0.8814
                let k = match shape {
                    PulseShape::Gaussian => 2.0 * (2f64.ln() / std::f64::consts::PI).sqrt(),
                    PulseShape::Sech2 => 0.881_373_587,
                    PulseShape::Square => 1.0,
                };
                k * e / duration_s.max(1e-30)
            }
        }
    }
    pub fn duration(&self) -> Option<f64> {
        match self {
            Emission::Cw => None,
            Emission::Pulsed { duration_s, .. } => Some(*duration_s),
        }
    }
}

/// One surface of an imported sequential prescription (e.g. Zemax .zmx).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StackSurface {
    /// Vertex position along the element's local z (mm).
    pub z_mm: f64,
    /// Radius of curvature (mm, ±inf = flat).
    pub radius_mm: f64,
    #[serde(default)]
    pub conic: f64,
    /// Even asphere coefficients A4, A6, … (mm^-3, mm^-5, …).
    #[serde(default)]
    pub asph: Vec<f64>,
    /// General polynomial coefficients β₁…βₙ of r¹…rⁿ (Zemax odd asphere, axicons).
    #[serde(default)]
    pub odd_asph: Vec<f64>,
    /// Forbes Q-bfs departure (Zemax Q-type asphere, type 0).
    #[serde(default)]
    pub qbfs: Option<crate::geometry::Qbfs>,
    /// Physical (mechanical) semi-diameter of the surface.
    pub semi_diameter_mm: f64,
    /// Specified clear-aperture semi-diameter (informational).
    #[serde(default)]
    pub clear_semi_diameter_mm: Option<f64>,
    /// Medium after this surface (None = ambient).
    #[serde(default)]
    pub material_after: Option<String>,
    #[serde(default)]
    pub coating: Coating,
    /// Perfect reflector (Zemax MIRROR).
    #[serde(default)]
    pub mirror: bool,
    #[serde(default)]
    pub comment: String,
}

/// Triangle mesh in element-local coordinates (mm).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MeshSpec {
    pub name: String,
    /// "absorber" (mechanical part, perfectly absorbing) or "display" (drawing only).
    pub role: String,
    #[serde(default)]
    pub material: String,
    pub positions: Vec<f32>,
    pub indices: Vec<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Emitter {
    Point,
    Disk { radius_mm: f64 },
    Rect { width_mm: f64, height_mm: f64 },
    /// Spherical emitting surface (e.g. bulb), emits outward over the whole sphere.
    Sphere { radius_mm: f64 },
    /// Gaussian intensity profile (1/e² intensity radius).
    Gaussian { w_mm: f64 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Angular {
    /// Radiance independent of angle (I ∝ cosθ), optionally truncated.
    Lambertian { max_half_angle_deg: f64 },
    /// Uniform in solid angle inside a cone.
    UniformCone { half_angle_deg: f64 },
    /// Gaussian angular intensity with 1/e² half-angle θ (paraxial).
    Gaussian { half_angle_deg: f64 },
    Isotropic,
    Collimated,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Coating {
    None,
    /// Layers listed from the outside (ambient side) toward the substrate.
    Layers { layers: Vec<LayerSpec> },
    /// Stack formula like "(HL)^8 H" with quarter-wave optical thicknesses at `design_nm`.
    /// "2L" = half-wave of L. Letters H, L, M map to the given materials. Listed ambient → substrate.
    Stack { formula: String, design_nm: f64, high: String, low: String, #[serde(default)] mid: Option<String>, #[serde(default)] aoi_deg: f64 },
    /// Single quarter-wave layer AR at `design_nm`.
    QuarterWaveAr { material: String, design_nm: f64 },
    /// Opaque metal film (thickness nm) with optional dielectric protective layer.
    Metal { metal: String, thickness_nm: f64, #[serde(default)] overcoat: Option<LayerSpec> },
    /// Idealised, polarisation- and wavelength-independent: reflectance R and absorptance A.
    Ideal { reflectance: f64, #[serde(default)] absorptance: f64 },
    /// Measured R(λ) (and optionally T(λ)) curves, e.g. vendor raw data (see `TabulatedCoating`).
    Tabulated(TabulatedCoating),
}

/// Measured coating performance at one or more angles of incidence (in air). Other angles use
/// the thin-film blue shift λ(θ) = λ₀·√(1 − sin²θ/n_eff²) (H. A. Macleod, "Thin-Film Optical
/// Filters", 5th ed., ch. on tilted filters), interpolating between measured angles.
/// The data carry no phase: amplitudes follow the `Ideal` convention r_s = −√R_s, r_p = +√R_p.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TabulatedCoating {
    pub name: String,
    /// Data source / citation (e.g. "Thorlabs raw data, e02reflectiondata.xlsx").
    #[serde(default)]
    pub source: String,
    /// What happens to the light that is not reflected when no T is given.
    #[serde(default)]
    pub kind: TabulatedKind,
    pub curves: Vec<CoatingCurve>,
    /// Effective index [s, p] for the angular shift; None = fit from two measured angles where
    /// possible, else 1.7 (flagged as assumed). Not used for metal films.
    #[serde(default)]
    pub n_eff: Option<[f64; 2]>,
    /// Metal films: catalogue metal whose Fresnel reflectance ratio R(θ)/R(θ_meas) extrapolates
    /// the curves beyond the measured angles (protective overcoat neglected).
    #[serde(default)]
    pub fresnel_metal: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum TabulatedKind {
    /// Lossless dielectric stack: T = 1 − R.
    #[default]
    Dielectric,
    /// Opaque metal film: T = 0, A = 1 − R.
    Metal,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum CurvePol {
    Unpolarized,
    S,
    P,
}

/// One measured curve: fractions (0–1) versus vacuum wavelength in nm.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CoatingCurve {
    pub aoi_deg: f64,
    pub pol: CurvePol,
    pub wl_nm: Vec<f64>,
    pub r: Vec<f64>,
    #[serde(default)]
    pub t: Option<Vec<f64>>,
}

impl Default for Coating {
    fn default() -> Self {
        Coating::None
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LayerSpec {
    pub material: String,
    pub thickness_nm: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum GratingModel {
    /// Fixed absolute diffraction efficiencies per order.
    Table { orders: Vec<(i32, f64)> },
    /// Scalar thin sinusoidal phase grating: η_m = J_m²(φ), φ = 2π h cosθ/λ (reflection: ×2·½).
    Sinusoidal { depth_nm: f64, max_order: i32 },
    /// Scalar blazed grating: η_m = sinc²(m − λ_B/λ · cos-correction), blaze wavelength in 1st order Littrow.
    Blazed { blaze_nm: f64, max_order: i32 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Hole {
    Circle { diameter_mm: f64 },
    Rect { width_mm: f64, height_mm: f64 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ElementKind {
    LaserSource {
        power_w: f64,
        spectrum: Spectrum,
        /// 1/e² intensity radius at the waist, x and y (mm).
        waist_mm: [f64; 2],
        /// Position of the waist along the axis relative to the source (mm, + = downstream).
        waist_z_mm: [f64; 2],
        /// Beam quality factors M²x, M²y (≥ 1).
        m2: [f64; 2],
        #[serde(default)]
        polarization: Polarization,
        #[serde(default)]
        rays: Option<usize>,
        /// CW or pulsed operation (power_w is the average power).
        #[serde(default)]
        emission: Emission,
    },
    ExtendedSource {
        power_w: f64,
        spectrum: Spectrum,
        emitter: Emitter,
        angular: Angular,
        #[serde(default)]
        polarization: Polarization,
        #[serde(default)]
        rays: Option<usize>,
    },
    /// Rotationally symmetric (or cylindrical) singlet; surface 1 faces −z (incoming light).
    /// Radii: + means centre of curvature on the +z side (standard optics convention).
    Lens {
        diameter_mm: f64,
        center_thickness_mm: f64,
        material: String,
        r1_mm: f64,
        r2_mm: f64,
        #[serde(default)]
        k1: f64,
        #[serde(default)]
        k2: f64,
        #[serde(default)]
        asph1: Vec<f64>,
        #[serde(default)]
        asph2: Vec<f64>,
        #[serde(default)]
        cylindrical: bool,
        #[serde(default)]
        coating1: Coating,
        #[serde(default)]
        coating2: Coating,
    },
    /// Cemented doublet (three surfaces, two glasses).
    Doublet {
        diameter_mm: f64,
        r1_mm: f64,
        r2_mm: f64,
        r3_mm: f64,
        t1_mm: f64,
        t2_mm: f64,
        material1: String,
        material2: String,
        #[serde(default)]
        coating1: Coating,
        #[serde(default)]
        coating3: Coating,
    },
    /// Mirror: reflective face at local z = 0 facing −z; substrate behind it.
    Mirror {
        diameter_mm: f64,
        thickness_mm: f64,
        substrate: String,
        /// Radius of curvature (− = concave toward incoming light), ∞ = flat.
        radius_mm: f64,
        #[serde(default)]
        conic: f64,
        /// Decentre of the clear aperture (off-axis parabolas etc.), mm.
        #[serde(default)]
        decenter_mm: [f64; 2],
        coating: Coating,
        #[serde(default)]
        back_coating: Coating,
    },
    /// Isosceles triangular prism extruded along local y (apex at +x).
    Prism {
        apex_angle_deg: f64,
        leg_mm: f64,
        height_mm: f64,
        material: String,
        #[serde(default)]
        coating: Coating,
    },
    /// Cube beamsplitter; the coated diagonal reflects +z light toward local +x.
    BeamsplitterCube {
        size_mm: f64,
        material: String,
        coating: Coating,
        #[serde(default)]
        face_coating: Coating,
    },
    /// Plane diffraction grating; grooves along local y (vertical), grating vector along
    /// local x, so dispersion lies in the table plane. Reflective gratings reflect toward −z.
    Grating {
        width_mm: f64,
        height_mm: f64,
        lines_per_mm: f64,
        reflective: bool,
        model: GratingModel,
        /// Overall reflectance/transmittance scale (e.g. metal coating reflectance).
        #[serde(default = "one")]
        efficiency_scale: f64,
    },
    /// Uniaxial plate with the optic axis in the plate plane at `axis_deg` from local x.
    Waveplate {
        diameter_mm: f64,
        thickness_mm: f64,
        material: String,
        axis_deg: f64,
        #[serde(default)]
        coating: Coating,
    },
    /// Ideal thin linear polariser (Jones), transmission axis at `axis_deg` from local x.
    Polarizer {
        diameter_mm: f64,
        axis_deg: f64,
        /// Principal transmittance along the pass axis.
        transmission: f64,
        /// Extinction ratio T_pass / T_block (e.g. 1e5).
        extinction_ratio: f64,
    },
    /// Opaque, perfectly absorbing plate with an opening.
    Aperture { outer_mm: f64, hole: Hole },
    /// Perfectly absorbing block with a lumped thermal model.
    BeamDump {
        width_mm: f64,
        height_mm: f64,
        depth_mm: f64,
        thermal_material: String,
        #[serde(default)]
        thermal: Option<Thermal>,
        /// Convective heat-transfer coefficient W/(m²K) (≈5–10 still air, 20–100 forced).
        #[serde(default = "default_h")]
        convection_w_m2k: f64,
        #[serde(default = "default_tamb")]
        ambient_c: f64,
        /// Duration of the transient temperature curve (s).
        #[serde(default = "default_duration")]
        duration_s: f64,
    },
    /// Radially symmetric beam tube / guard: an opaque, perfectly absorbing pipe that starts at
    /// the element origin heading along local +z and follows straight sections and circular
    /// bends (see `tube`).
    BeamTube {
        inner_diameter_mm: f64,
        wall_mm: f64,
        segments: Vec<TubeSegment>,
        /// Largest deviation of the tessellated wall from the true surfaces (mm).
        #[serde(default = "default_tube_tol")]
        tolerance_mm: f64,
    },
    /// Uniaxial crystal block with double refraction (e.g. calcite beam displacer). The optic
    /// axis lies in the local x–z plane at `axis_deg` from the local z axis.
    BeamDisplacer {
        width_mm: f64,
        height_mm: f64,
        length_mm: f64,
        material: String,
        axis_deg: f64,
        #[serde(default)]
        coating: Coating,
    },
    /// χ⁽²⁾ crystal for frequency conversion (SHG / SFG). The optic axis is at `theta_deg`
    /// from the local z axis, tilted toward local x rotated by `axis_azimuth_deg` about z
    /// (0 = horizontal plane). `phi_deg` is the crystal azimuth entering d_eff.
    NonlinearCrystal {
        width_mm: f64,
        height_mm: f64,
        length_mm: f64,
        material: String,
        theta_deg: f64,
        #[serde(default)]
        axis_azimuth_deg: f64,
        #[serde(default = "default_phi")]
        phi_deg: f64,
        /// "shg_i" | "shg_ii" | "sfg_i" | "sfg_ii"
        process: String,
        /// Override of the effective nonlinear coefficient (pm/V).
        #[serde(default)]
        d_eff_pm_v: Option<f64>,
        #[serde(default)]
        coating: Coating,
        /// Transverse grid of the conversion solver.
        #[serde(default = "default_nlo_grid")]
        grid: usize,
    },
    /// Imported catalogue part: exact optical prescription + mechanical meshes.
    Assembly {
        #[serde(default)]
        part_number: String,
        #[serde(default)]
        description: String,
        surfaces: Vec<StackSurface>,
        #[serde(default)]
        meshes: Vec<MeshSpec>,
        #[serde(default)]
        notes: Vec<String>,
    },
    /// Rectangular detector plane; records power, irradiance map, spectrum, polarisation.
    Detector {
        width_mm: f64,
        height_mm: f64,
        nx: usize,
        ny: usize,
        /// Transparent probe: records but does not block or perturb the beam.
        #[serde(default)]
        transparent: bool,
        /// Include this detector in the coherent (wave-optics) calculation. Paths that reach
        /// no wave-enabled detector are not propagated.
        #[serde(default = "yes")]
        wave: bool,
    },
}

/// One piece of a beam tube's centreline.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TubeSegment {
    Straight { length_mm: f64 },
    /// Circular bend of centreline radius `radius_mm` through `angle_deg`. `toward_deg` is the
    /// bend direction in the current cross-section: 0 = toward the tube's local +x (sideways on
    /// the table for an unrotated tube), 90 = toward local +y (up). `radius_mm` = 0 makes a
    /// mitred corner (sharp elbow, e.g. around a fold mirror).
    Bend {
        radius_mm: f64,
        angle_deg: f64,
        #[serde(default)]
        toward_deg: f64,
    },
}

fn default_tube_tol() -> f64 {
    0.002
}
fn one() -> f64 {
    1.0
}
fn default_phi() -> f64 {
    90.0
}
fn default_nlo_grid() -> usize {
    128
}
fn default_h() -> f64 {
    10.0
}
fn default_tamb() -> f64 {
    22.0
}
fn default_duration() -> f64 {
    600.0
}

impl ElementKind {
    pub fn is_source(&self) -> bool {
        matches!(self, ElementKind::LaserSource { .. } | ElementKind::ExtendedSource { .. })
    }
}
