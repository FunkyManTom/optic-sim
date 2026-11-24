//! Converts a `Scene` into the flat, trace-ready `World` representation.

use crate::geometry::{Bound, Shape};
use crate::material::{self, Material, Thermal};
use crate::math::{C64, Frame, Mat3, Vec3, c};
use crate::mesh::Mesh;
use crate::scene::*;
use crate::spectrum::SpectrumSampler;
use crate::thinfilm::{self, FresnelResult};
use std::collections::HashMap;

pub type MediumId = usize;
pub const AMBIENT: MediumId = 0;

#[derive(Clone, Debug)]
pub struct Medium {
    pub mat: Material,
    /// Element (scene index) that owns this volume; None for the ambient.
    pub owner: Option<usize>,
    /// Optic axis (world) for uniaxial media.
    pub optic_axis: Option<Vec3>,
    /// Split rays into ordinary and extraordinary rays (walk-off). When false a uniaxial
    /// medium acts as a thin retarder on a single ray (waveplates).
    pub double_refraction: bool,
}

/// Coating resolved to concrete materials, ordered from the surface's −normal ("neg") side
/// toward its +normal ("pos") side.
#[derive(Clone, Debug)]
pub enum ResolvedCoating {
    None,
    Layers(Vec<(Material, f64)>), // (material, thickness µm)
    Ideal { r: f64, a: f64 },
    Tabulated(std::sync::Arc<crate::tabcoat::TabModel>),
}

impl ResolvedCoating {
    /// Amplitude/power coefficients for light incident from medium index `n_in` onto exit
    /// medium `n_out`. `from_neg` = light travels from the neg side to the pos side.
    pub fn compute(&self, n_in: C64, n_out: C64, cos_i: f64, wl_um: f64, from_neg: bool) -> FresnelResult {
        match self {
            ResolvedCoating::None => thinfilm::fresnel(n_in, n_out, cos_i, wl_um),
            ResolvedCoating::Layers(layers) => {
                let mut ns = Vec::with_capacity(layers.len() + 2);
                let mut ds = Vec::with_capacity(layers.len());
                ns.push(n_in);
                let mut push = |(m, d): &(Material, f64)| {
                    ns.push(m.index(wl_um));
                    ds.push(*d);
                };
                if from_neg {
                    layers.iter().for_each(&mut push);
                } else {
                    layers.iter().rev().for_each(&mut push);
                }
                ns.push(n_out);
                thinfilm::tmm(&ns, &ds, cos_i, wl_um)
            }
            ResolvedCoating::Ideal { r, a } => {
                // Use the bare interface for refraction geometry/TIR, override magnitudes.
                let bare = thinfilm::fresnel(n_in, n_out, cos_i, wl_um);
                let tir = bare.big_ts == 0.0 && bare.big_tp == 0.0;
                let (rr, tt) = if tir { (1.0, 0.0) } else { (*r, (1.0 - r - a).max(0.0)) };
                // The tracer rescales |t| so that |τ|² equals the power coefficient, so only
                // the (zero) phase of t matters here.
                let t_amp = if tt > 0.0 { 1.0 } else { 0.0 };
                FresnelResult {
                    rs: c(-rr.sqrt(), 0.0),
                    rp: c(rr.sqrt(), 0.0),
                    ts: c(t_amp, 0.0),
                    tp: c(t_amp, 0.0),
                    big_rs: rr,
                    big_rp: rr,
                    big_ts: tt,
                    big_tp: tt,
                    cos_t: bare.cos_t,
                }
            }
            ResolvedCoating::Tabulated(m) => {
                // Bare interface for refraction geometry/TIR; measured magnitudes otherwise.
                // The curves were measured in air: use the equivalent air angle n_in·sinθ_in
                // (n·sinθ is invariant through a planar stack; n_air ≈ 1 within 3·10⁻⁴).
                let bare = thinfilm::fresnel(n_in, n_out, cos_i, wl_um);
                let tir = bare.big_ts == 0.0 && bare.big_tp == 0.0;
                let sin_air = n_in.re * (1.0 - cos_i * cos_i).max(0.0).sqrt();
                let (rs, rp, ts, tp) = if tir {
                    (1.0, 1.0, 0.0, 0.0)
                } else {
                    let e = m.eval(wl_um * 1e3, sin_air);
                    (e.r[0], e.r[1], e.t[0], e.t[1])
                };
                FresnelResult {
                    rs: c(-rs.sqrt(), 0.0),
                    rp: c(rp.sqrt(), 0.0),
                    ts: c(if ts > 0.0 { 1.0 } else { 0.0 }, 0.0),
                    tp: c(if tp > 0.0 { 1.0 } else { 0.0 }, 0.0),
                    big_rs: rs,
                    big_rp: rp,
                    big_ts: ts,
                    big_tp: tp,
                    cos_t: bare.cos_t,
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub enum GratingEff {
    Table(Vec<(i32, f64)>),
    Sinusoidal { depth_um: f64, max_order: i32, n_sub: Material },
    Blazed { blaze_um: f64, max_order: i32 },
}

#[derive(Clone, Debug)]
pub enum SurfKind {
    Interface { m_neg: MediumId, m_pos: MediumId, coating: ResolvedCoating },
    Absorber,
    Detector { det: usize, transparent: bool },
    Grating { lines_per_mm: f64, reflective: bool, eff: GratingEff, scale: f64 },
    Polarizer { axis_local: Vec3, t_pass: f64, t_block: f64 },
}

#[derive(Clone, Debug)]
pub struct Surface {
    pub elem: usize,
    pub frame: Frame,
    pub shape: Shape,
    pub bound: Bound,
    pub kind: SurfKind,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct ElemInfo {
    pub scene_index: usize,
    pub id: String,
    pub name: String,
    pub center: Vec3,
    pub radius: f64,
    pub surfaces: std::ops::Range<usize>,
    pub frame: Frame,
    /// Indices into `World::meshes` (absorbing mechanical parts).
    pub meshes: Vec<usize>,
}

/// An absorbing triangle mesh placed in the world (mounts, housings).
#[derive(Clone, Debug)]
pub struct MeshInst {
    pub elem: usize,
    pub frame: Frame,
    pub mesh: std::sync::Arc<Mesh>,
}

#[derive(Clone, Debug)]
pub enum SourceGeom {
    Laser { waist: [f64; 2], waist_z: [f64; 2], m2: [f64; 2] },
    Extended { emitter: Emitter, angular: Angular },
}

#[derive(Clone, Debug)]
pub struct SourceDef {
    pub scene_index: usize,
    pub id: String,
    pub frame: Frame,
    pub power: f64,
    pub sampler: SpectrumSampler,
    pub mean_wl_um: f64,
    pub geom: SourceGeom,
    /// Jones vector in local (x, y); None = unpolarised.
    pub jones: Option<[C64; 2]>,
    pub rays: usize,
    pub emission: Emission,
    pub spectrum: crate::spectrum::Spectrum,
    /// Set for beams generated by frequency conversion (description of the origin).
    pub generated_by: Option<String>,
}

#[derive(Clone, Debug)]
pub struct DetectorDef {
    pub scene_index: usize,
    pub id: String,
    pub frame: Frame,
    pub width: f64,
    pub height: f64,
    pub nx: usize,
    pub ny: usize,
    pub wave: bool,
}

#[derive(Clone, Debug)]
pub struct TubeDef {
    pub scene_index: usize,
    pub id: String,
    pub pieces: Vec<crate::tube::Piece>,
    pub length_mm: f64,
    pub inner_r: f64,
}

#[derive(Clone, Debug)]
pub struct DumpDef {
    pub scene_index: usize,
    pub id: String,
    pub thermal: Thermal,
    pub material_name: String,
    pub volume_m3: f64,
    pub area_m2: f64,
    pub front_area_m2: f64,
    pub h: f64,
    pub ambient_c: f64,
    pub duration_s: f64,
}

pub struct World {
    pub media: Vec<Medium>,
    pub surfaces: Vec<Surface>,
    pub elements: Vec<ElemInfo>,
    pub sources: Vec<SourceDef>,
    pub detectors: Vec<DetectorDef>,
    pub dumps: Vec<DumpDef>,
    pub meshes: Vec<MeshInst>,
    pub tubes: Vec<TubeDef>,
    /// scene element index → index into `elements`
    pub elem_of: Vec<Option<usize>>,
    /// Frequency-conversion results (depletion of the fundamentals).
    pub conversions: Vec<crate::convert::Conversion>,
    pub warnings: Vec<String>,
    /// Bounding-volume hierarchy over `elements` (built once at the end of `build`).
    pub bvh: crate::bvh::Bvh,
}

impl World {
    /// Depletion map if a ray of `source` passing from `from_medium` into `into_medium` enters a
    /// converting crystal for which that source is an input.
    pub fn conversion_into(&self, into_medium: usize, from_medium: usize, source: usize) -> Option<&crate::convert::DepMap> {
        if into_medium == from_medium {
            return None;
        }
        self.conversions.iter().filter(|c| c.medium == into_medium).flat_map(|c| c.maps.iter()).find(|m| m.source == source)
    }

    /// Hits with `surf >= surfaces.len()` refer to meshes.
    pub fn mesh_of_hit(&self, surf: usize) -> Option<&MeshInst> {
        surf.checked_sub(self.surfaces.len()).map(|i| &self.meshes[i])
    }
    pub fn surface_name(&self, surf: usize) -> String {
        match self.mesh_of_hit(surf) {
            Some(m) => format!("{}: {}", self.elements[self.elem_of[m.elem].unwrap()].name, m.mesh.name),
            None => self.surfaces[surf].name.clone(),
        }
    }
}

pub struct Builder<'a> {
    scene: &'a Scene,
    mats: HashMap<String, Material>,
    world: World,
}

/// Compact number for messages (scientific notation for very large or small values).
fn num(v: f64) -> String {
    if v != 0.0 && (v.abs() >= 1e6 || v.abs() < 1e-3) { format!("{v:.3e}") } else { format!("{v}") }
}

/// Physical-validity checks of one element (positive sizes, valid spectra and pulse data).
/// Returning an error here is better than tracing degenerate geometry into NaN or a hang.
fn validate_element(e: &ElementSpec) -> Result<(), String> {
    // sizes: positive and below 10 km (larger values only overflow the geometry)
    let pos = |name: &str, v: f64| if v.is_finite() && v > 0.0 && v <= 1e7 { Ok(()) } else { Err(format!("{name} must be > 0 and ≤ 1e7 mm (got {})", num(v))) };
    let nonneg = |name: &str, v: f64| if v.is_finite() && v >= 0.0 { Ok(()) } else { Err(format!("{name} must be ≥ 0 (got {})", num(v))) };
    for (n, v) in [("x", e.position[0]), ("y", e.position[1]), ("z", e.position[2]), ("yaw", e.yaw), ("pitch", e.pitch), ("roll", e.roll)] {
        if !v.is_finite() || v.abs() > 1e9 {
            return Err(format!("{n} = {v} is not a usable position/angle"));
        }
    }
    // refractive / IR optics domain: 1 nm – 1 mm (all catalogue data lie within 0.15–25 µm)
    let wl = |name: &str, v: f64| if v.is_finite() && (1.0..=1e6).contains(&v) { Ok(()) } else { Err(format!("{name} must lie in 1 nm – 1 mm (got {v} nm)")) };
    let spectrum = |s: &crate::spectrum::Spectrum| -> Result<(), String> {
        use crate::spectrum::Spectrum as S;
        match s {
            S::Monochromatic { wl_nm } => wl("wavelength", *wl_nm),
            S::Gaussian { center_nm, fwhm_nm } | S::Lorentzian { center_nm, fwhm_nm } => {
                wl("centre wavelength", *center_nm)?;
                nonneg("line width", *fwhm_nm)
            }
            S::Blackbody { temp_k, min_nm, max_nm } => {
                pos("temperature", *temp_k)?;
                wl("band start", *min_nm)?;
                wl("band end", *max_nm)?;
                if max_nm > min_nm { Ok(()) } else { Err("blackbody band needs max > min".into()) }
            }
            S::Lines { lines } => {
                if lines.is_empty() {
                    return Err("emission-line spectrum has no lines".into());
                }
                lines.iter().try_for_each(|l| wl("line wavelength", l.wl_nm))
            }
            S::Tabulated { wl_nm, power } => {
                if wl_nm.len() < 2 || wl_nm.len() != power.len() || wl_nm.iter().any(|w| !(*w >= 1.0 && *w <= 1e6)) || power.iter().any(|p| !(*p >= 0.0)) || power.iter().sum::<f64>() <= 0.0 {
                    return Err("tabulated spectrum needs ≥ 2 points, λ > 0, power ≥ 0 and some power".into());
                }
                Ok(())
            }
        }
    };
    if let Some(l) = &e.lidt {
        if let Some(p) = &l.pulsed {
            for (n, v) in [("LIDT fluence", p.fluence_j_cm2), ("LIDT pulse length", p.pulse_s), ("LIDT wavelength", p.wl_nm)] {
                if !(v.is_finite() && v > 0.0) {
                    return Err(format!("{n} must be > 0 (got {})", num(v)));
                }
            }
        }
        if let Some(c) = &l.cw {
            for (n, v) in [("CW LIDT", c.w_per_cm), ("CW LIDT wavelength", c.wl_nm)] {
                if !(v.is_finite() && v > 0.0) {
                    return Err(format!("{n} must be > 0 (got {})", num(v)));
                }
            }
        }
        if let Some(b) = &l.bulk {
            for (n, v) in [("bulk threshold", b.intensity_w_cm2), ("bulk threshold pulse length", b.pulse_s), ("bulk threshold wavelength", b.wl_nm)] {
                if !(v.is_finite() && v > 0.0) {
                    return Err(format!("{n} must be > 0 (got {})", num(v)));
                }
            }
        }
    }
    match &e.kind {
        ElementKind::LaserSource { power_w, spectrum: sp, emission, waist_mm, waist_z_mm, .. } => {
            nonneg("power", *power_w)?;
            for w in waist_mm {
                pos("waist", *w)?;
            }
            for z in waist_z_mm {
                if !(z.is_finite() && z.abs() <= 1e9) {
                    return Err(format!("waist position {z} is not usable"));
                }
            }
            spectrum(sp)?;
            if let crate::scene::Emission::Pulsed { duration_s, rep_rate_hz, .. } = emission {
                pos("pulse duration", *duration_s)?;
                pos("repetition rate", *rep_rate_hz)?;
            }
        }
        ElementKind::ExtendedSource { power_w, spectrum: sp, .. } => {
            nonneg("power", *power_w)?;
            spectrum(sp)?;
        }
        ElementKind::Lens { diameter_mm, center_thickness_mm, .. } | ElementKind::Waveplate { diameter_mm, thickness_mm: center_thickness_mm, .. } => {
            pos("diameter", *diameter_mm)?;
            pos("thickness", *center_thickness_mm)?;
        }
        ElementKind::Doublet { diameter_mm, t1_mm, t2_mm, .. } => {
            pos("diameter", *diameter_mm)?;
            pos("thickness 1", *t1_mm)?;
            pos("thickness 2", *t2_mm)?;
        }
        ElementKind::Mirror { diameter_mm, thickness_mm, decenter_mm, .. } => {
            pos("diameter", *diameter_mm)?;
            pos("thickness", *thickness_mm)?;
            if decenter_mm.iter().any(|v| !(v.is_finite() && v.abs() <= 1e7)) {
                return Err("mirror decentre must be finite and ≤ 1e7 mm".into());
            }
        }
        ElementKind::Polarizer { diameter_mm, transmission, extinction_ratio, .. } => {
            pos("diameter", *diameter_mm)?;
            if !(0.0..=1.0).contains(transmission) {
                return Err(format!("polariser transmission must lie in [0, 1] (got {transmission})"));
            }
            if !(*extinction_ratio >= 1.0) {
                return Err(format!("extinction ratio must be ≥ 1 (got {extinction_ratio})"));
            }
        }
        ElementKind::Prism { apex_angle_deg, leg_mm, height_mm, .. } => {
            pos("leg", *leg_mm)?;
            pos("height", *height_mm)?;
            if !(*apex_angle_deg > 0.0 && *apex_angle_deg < 180.0) {
                return Err("apex angle must lie in (0, 180)°".into());
            }
        }
        ElementKind::BeamsplitterCube { size_mm, .. } => pos("size", *size_mm)?,
        ElementKind::Grating { width_mm, height_mm, lines_per_mm, .. } => {
            pos("width", *width_mm)?;
            pos("height", *height_mm)?;
            nonneg("lines per mm", *lines_per_mm)?;
        }
        ElementKind::Aperture { outer_mm, hole } => {
            pos("outer size", *outer_mm)?;
            match hole {
                crate::scene::Hole::Circle { diameter_mm } => nonneg("hole diameter", *diameter_mm)?,
                crate::scene::Hole::Rect { width_mm, height_mm } => {
                    nonneg("hole width", *width_mm)?;
                    nonneg("hole height", *height_mm)?;
                }
            }
        }
        ElementKind::BeamDump { width_mm, height_mm, depth_mm, convection_w_m2k, duration_s, .. } => {
            pos("width", *width_mm)?;
            pos("height", *height_mm)?;
            pos("depth", *depth_mm)?;
            nonneg("convection coefficient", *convection_w_m2k)?;
            pos("transient duration", *duration_s)?;
        }
        ElementKind::BeamDisplacer { width_mm, height_mm, length_mm, .. } | ElementKind::NonlinearCrystal { width_mm, height_mm, length_mm, .. } => {
            pos("width", *width_mm)?;
            pos("height", *height_mm)?;
            pos("length", *length_mm)?;
            if let ElementKind::NonlinearCrystal { grid, .. } = &e.kind {
                if !(16..=1024).contains(grid) {
                    return Err(format!("conversion grid must lie in 16–1024 (got {grid})"));
                }
            }
        }
        ElementKind::Detector { width_mm, height_mm, nx, ny, .. } => {
            pos("width", *width_mm)?;
            pos("height", *height_mm)?;
            // each thread keeps its own map: 2048² pixels ≈ 32 MB per thread
            if !(1..=2048).contains(nx) || !(1..=2048).contains(ny) {
                return Err(format!("detector pixels must lie in 1–2048 per side (got {nx} × {ny})"));
            }
        }
        _ => {}
    }
    Ok(())
}

/// Reject settings that have no meaning (rather than running into nonsense or forever).
fn check_settings(st: &crate::scene::Settings) -> Result<(), String> {
    let frac = |name: &str, v: f64| if v.is_finite() && (0.0..1.0).contains(&v) { Ok(()) } else { Err(format!("Settings: {name} must lie in [0, 1), got {v}")) };
    frac("min relative power", st.min_relative_power)?;
    frac("roulette threshold", st.roulette_relative_power)?;
    frac("wave min path power", st.wave.min_path_power)?;
    // memory bounds: a 2048² field is ≈ 130 MB per polarisation component and path
    if !(16..=2048).contains(&st.wave.grid) {
        return Err(format!("Settings: wave-optics grid must lie in 16–2048 (got {})", st.wave.grid));
    }
    if st.max_display_segments > 2_000_000 {
        return Err(format!("Settings: displayed segments are limited to 2 000 000 (got {})", st.max_display_segments));
    }
    if st.wave.realizations == 0 {
        return Err("Settings: M² realisations must be ≥ 1".into());
    }
    if !(st.caustic_step_mm > 0.0 && st.caustic_step_mm.is_finite()) {
        return Err(format!("Settings: caustic step must be > 0 (got {})", st.caustic_step_mm));
    }
    if !(st.ghost.min_power > 0.0 && st.ghost.min_power < 1.0) {
        return Err(format!("Settings: ghost cutoff must lie in (0, 1) (got {})", st.ghost.min_power));
    }
    Ok(())
}

pub fn build(scene: &Scene) -> Result<World, String> {
    check_settings(&scene.settings)?;
    let mut ids = std::collections::HashSet::new();
    for e in &scene.elements {
        if !ids.insert(e.id.as_str()) {
            return Err(format!("duplicate element id '{}' ({}): ids must be unique", e.id, e.name));
        }
    }
    let mut mats: HashMap<String, Material> = HashMap::new();
    for m in material::catalog() {
        mats.insert(m.name.to_lowercase(), m);
    }
    for m in &scene.materials {
        mats.insert(m.name.to_lowercase(), m.clone());
    }
    let ambient = mats
        .get(&scene.ambient.to_lowercase())
        .cloned()
        .ok_or_else(|| format!("unknown ambient material '{}'", scene.ambient))?;
    let mut b = Builder {
        scene,
        mats,
        world: World {
            media: vec![Medium { mat: ambient, owner: None, optic_axis: None, double_refraction: false }],
            surfaces: vec![],
            elements: vec![],
            sources: vec![],
            detectors: vec![],
            dumps: vec![],
            meshes: vec![],
            tubes: vec![],
            elem_of: vec![None; scene.elements.len()],
            conversions: vec![],
            warnings: vec![],
            bvh: Default::default(),
        },
    };
    for (i, e) in scene.elements.iter().enumerate() {
        if !e.enabled {
            continue;
        }
        b.element(i, e).map_err(|err| format!("{} ({}): {}", e.name, e.id, err))?;
    }
    // Warn when a source wavelength lies outside a material's data range.
    let mut w = b.world;
    w.bvh = crate::bvh::Bvh::build(&w.elements.iter().map(|e| (e.center, e.radius)).collect::<Vec<_>>());
    let mut used: Vec<&Material> = w.media.iter().map(|m| &m.mat).collect();
    for s in &w.surfaces {
        if let SurfKind::Interface { coating: ResolvedCoating::Layers(l), .. } = &s.kind {
            used.extend(l.iter().map(|(m, _)| m));
        }
    }
    let mut warn: Vec<String> = vec![];
    for src in &w.sources {
        for m in &used {
            if let Some([lo, hi]) = m.range_um {
                let msg = format!("{}: {:.1} nm is outside the data range of '{}' ({:.0}–{:.0} nm); values are extrapolated/clamped", src.id, src.mean_wl_um * 1e3, m.name, lo * 1e3, hi * 1e3);
                if (src.mean_wl_um < lo || src.mean_wl_um > hi) && !warn.contains(&msg) {
                    warn.push(msg);
                }
            }
        }
    }
    // every medium (and film) needs a usable index at every source wavelength
    for src in &w.sources {
        let (lo, hi) = src.spectrum.range_nm();
        for wl_nm in [lo, src.mean_wl_um * 1e3, hi] {
            for m in &used {
                let n = m.index(wl_nm * 1e-3);
                if !(n.re.is_finite() && n.im.is_finite() && n.re > 0.0) {
                    return Err(format!("{}: '{}' has no valid refractive index at {:.4} nm (its dispersion formula breaks down there; data range {})", src.id, m.name, wl_nm, m.range_um.map_or("unknown".into(), |[a, b]| format!("{:.0}–{:.0} nm", a * 1e3, b * 1e3))));
                }
            }
        }
    }
    // Measured coatings: source wavelengths outside the data (or outside the metal's index data)
    for surf in &w.surfaces {
        let SurfKind::Interface { coating: ResolvedCoating::Tabulated(m), .. } = &surf.kind else { continue };
        for src in &w.sources {
            let (lo, hi) = src.spectrum.range_nm();
            for wl in [lo, src.mean_wl_um * 1e3, hi] {
                if !m.covers(wl) {
                    let msg = format!("{}: coating '{}' on {} has no measured data at {:.1} nm (data {:.0}–{:.0} nm); the nearest measured value is used", src.id, m.name, surf.name, wl, m.wl_range_nm[0], m.wl_range_nm[1]);
                    if !warn.contains(&msg) {
                        warn.push(msg);
                    }
                    break;
                }
            }
            if let Some(mt) = &m.metal {
                if let Some([a, b]) = mt.range_um {
                    if src.mean_wl_um < a || src.mean_wl_um > b {
                        let msg = format!("{}: the Fresnel angle extrapolation of '{}' uses {} index data outside its range ({:.0}–{:.0} nm)", src.id, m.name, mt.name, a * 1e3, b * 1e3);
                        if !warn.contains(&msg) {
                            warn.push(msg);
                        }
                    }
                }
            }
        }
    }
    w.warnings.extend(warn);
    Ok(w)
}

/// Orthonormal frame whose local z is `n` (given in element-local coordinates).
fn frame_with_normal(elem: &Frame, point_local: Vec3, n_local: Vec3) -> Frame {
    let n = n_local.normalize();
    let x = if n.y.abs() < 0.9 { Vec3::Y.cross(n).normalize() } else { n.any_perp() };
    let y = n.cross(x);
    let local_rot = Mat3::from_cols(x, y, n);
    Frame { origin: elem.to_world_point(point_local), rot: elem.rot.mul(&local_rot) }
}

/// Express half-spaces (point, outward normal) given in element-local coordinates in the
/// frame of a surface (also given by its element-local origin/rotation).
fn hull_in_surface(planes: &[(Vec3, Vec3)], skip: usize, elem: &Frame, surf: &Frame) -> Bound {
    let v = planes
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != skip)
        .map(|(_, (p, n))| {
            let pw = elem.to_world_point(*p);
            let nw = elem.to_world_dir(*n);
            (surf.to_local_point(pw), surf.to_local_dir(nw))
        })
        .collect();
    Bound::Hull(v)
}

impl<'a> Builder<'a> {
    fn mat(&self, name: &str) -> Result<Material, String> {
        self.mats.get(&name.to_lowercase()).cloned().ok_or_else(|| format!("unknown material '{name}'"))
    }

    fn medium(&mut self, mat: Material, owner: usize, axis: Option<Vec3>) -> MediumId {
        self.world.media.push(Medium { mat, owner: Some(owner), optic_axis: axis, double_refraction: false });
        self.world.media.len() - 1
    }

    /// Resolve a coating; `ambient_on_neg` tells whether the ambient side is the surface's
    /// neg side (layers are specified ambient → substrate).
    fn coating(&self, c: &Coating, ambient_on_neg: bool) -> Result<ResolvedCoating, String> {
        let mut layers: Vec<(Material, f64)> = match c {
            Coating::None => return Ok(ResolvedCoating::None),
            Coating::Ideal { reflectance, absorptance } => {
                if *reflectance < 0.0 || *absorptance < 0.0 || reflectance + absorptance > 1.0 + 1e-12 {
                    return Err("ideal coating needs R, A ≥ 0 and R + A ≤ 1".into());
                }
                return Ok(ResolvedCoating::Ideal { r: *reflectance, a: *absorptance });
            }
            Coating::Tabulated(t) => {
                let metal = t.fresnel_metal.as_deref().map(|m| self.mat(m)).transpose()?;
                return Ok(ResolvedCoating::Tabulated(std::sync::Arc::new(crate::tabcoat::TabModel::new(t, metal)?)));
            }
            Coating::Layers { layers } if layers.iter().any(|l| !(l.thickness_nm.is_finite() && l.thickness_nm >= 0.0 && l.thickness_nm <= 1e6)) => {
                return Err("coating layer thicknesses must lie in 0–1e6 nm".into());
            }
            Coating::QuarterWaveAr { design_nm, .. } | Coating::Stack { design_nm, .. } if !(design_nm.is_finite() && *design_nm > 0.0 && *design_nm <= 1e6) => {
                return Err(format!("coating design wavelength must lie in (0, 1e6] nm (got {design_nm})"));
            }
            Coating::Metal { thickness_nm, .. } if !(thickness_nm.is_finite() && *thickness_nm >= 0.0 && *thickness_nm <= 1e6) => {
                return Err(format!("metal film thickness must lie in 0–1e6 nm (got {thickness_nm})"));
            }
            Coating::Layers { layers } => {
                layers.iter().map(|l| Ok((self.mat(&l.material)?, l.thickness_nm * 1e-3))).collect::<Result<_, String>>()?
            }
            Coating::QuarterWaveAr { material, design_nm } => {
                let m = self.mat(material)?;
                let n = m.index(design_nm * 1e-3).re;
                vec![(m, design_nm * 1e-3 / (4.0 * n))]
            }
            Coating::Metal { metal, thickness_nm, overcoat } => {
                let mut v = vec![];
                if let Some(o) = overcoat {
                    v.push((self.mat(&o.material)?, o.thickness_nm * 1e-3));
                }
                v.push((self.mat(metal)?, thickness_nm * 1e-3));
                v
            }
            Coating::Stack { formula, design_nm, high, low, mid, aoi_deg } => {
                let h = self.mat(high)?;
                let l = self.mat(low)?;
                let m = match mid {
                    Some(m) => Some(self.mat(m)?),
                    None => None,
                };
                let seq = parse_stack(formula)?;
                let wl = design_nm * 1e-3;
                let n_amb = self.world.media[AMBIENT].mat.index(wl).re;
                let sin_a = n_amb * aoi_deg.to_radians().sin();
                seq.into_iter()
                    .map(|(sym, mult)| {
                        let mat = match sym {
                            'H' => h.clone(),
                            'L' => l.clone(),
                            'M' => m.clone().ok_or("stack uses M but no mid material given")?,
                            _ => unreachable!(),
                        };
                        let n = mat.index(wl).re;
                        let cos_l = (1.0 - (sin_a / n).powi(2)).max(1e-6).sqrt();
                        Ok((mat, mult * wl / (4.0 * n * cos_l)))
                    })
                    .collect::<Result<_, String>>()?
            }
        };
        if !ambient_on_neg {
            layers.reverse();
        }
        Ok(ResolvedCoating::Layers(layers))
    }

    fn push_surface(&mut self, s: Surface) {
        self.world.surfaces.push(s);
    }

    fn element(&mut self, idx: usize, e: &ElementSpec) -> Result<(), String> {
        validate_element(e)?;
        let frame = Frame::from_pose(e.position, e.yaw, e.pitch, e.roll);
        let first = self.world.surfaces.len();
        let name = if e.name.is_empty() { e.id.clone() } else { e.name.clone() };
        let mut radius = 1.0;
        let mut mesh_ids: Vec<usize> = vec![];
        let sname = |s: &str| format!("{name}: {s}");
        match &e.kind {
            ElementKind::LaserSource { power_w, spectrum, waist_mm, waist_z_mm, m2, polarization, rays, emission } => {
                if waist_mm.iter().any(|w| *w <= 0.0) || m2.iter().any(|m| *m < 1.0) {
                    return Err("laser needs waist > 0 and M² ≥ 1".into());
                }
                self.world.sources.push(SourceDef {
                    scene_index: idx,
                    id: e.id.clone(),
                    frame,
                    power: *power_w,
                    sampler: spectrum.sampler(),
                    mean_wl_um: spectrum.mean_nm() * 1e-3,
                    geom: SourceGeom::Laser { waist: *waist_mm, waist_z: *waist_z_mm, m2: *m2 },
                    jones: jones(polarization),
                    rays: rays.unwrap_or(self.scene.settings.rays_per_source),
                    emission: emission.clone(),
                    spectrum: spectrum.clone(),
                    generated_by: None,
                });
            }
            ElementKind::ExtendedSource { power_w, spectrum, emitter, angular, polarization, rays } => {
                self.world.sources.push(SourceDef {
                    scene_index: idx,
                    id: e.id.clone(),
                    frame,
                    power: *power_w,
                    sampler: spectrum.sampler(),
                    mean_wl_um: spectrum.mean_nm() * 1e-3,
                    geom: SourceGeom::Extended { emitter: emitter.clone(), angular: angular.clone() },
                    jones: jones(polarization),
                    rays: rays.unwrap_or(self.scene.settings.rays_per_source),
                    emission: Emission::Cw,
                    spectrum: spectrum.clone(),
                    generated_by: None,
                });
            }
            ElementKind::Lens { diameter_mm, center_thickness_mm, material, r1_mm, r2_mm, k1, k2, asph1, asph2, cylindrical, coating1, coating2 } => {
                let a = diameter_mm / 2.0;
                let ct = *center_thickness_mm;
                let s1 = Shape::conic(*r1_mm, *k1, asph1.clone(), *cylindrical);
                let s2 = Shape::conic(*r2_mm, *k2, asph2.clone(), *cylindrical);
                let (z1, z2) = (-ct / 2.0, ct / 2.0);
                check_edge(&s1, z1, &s2, z2, a, 0.0, 0.0)?;
                let g = self.medium(self.mat(material)?, idx, None);
                let c1 = self.coating(coating1, true)?;
                let c2 = self.coating(coating2, false)?;
                self.lens_surfaces(idx, &frame, &name, a, &[(s1, z1, c1), (s2, z2, c2)], &[g]);
                radius = (a * a + (ct / 2.0 + max_sag(a)).powi(2)).sqrt();
            }
            ElementKind::Doublet { diameter_mm, r1_mm, r2_mm, r3_mm, t1_mm, t2_mm, material1, material2, coating1, coating3 } => {
                let a = diameter_mm / 2.0;
                let tot = t1_mm + t2_mm;
                let z1 = -tot / 2.0;
                let z2 = z1 + t1_mm;
                let z3 = z2 + t2_mm;
                let s1 = Shape::conic(*r1_mm, 0.0, vec![], false);
                let s2 = Shape::conic(*r2_mm, 0.0, vec![], false);
                let s3 = Shape::conic(*r3_mm, 0.0, vec![], false);
                check_edge(&s1, z1, &s2, z2, a, 0.0, 0.0)?;
                check_edge(&s2, z2, &s3, z3, a, 0.0, 0.0)?;
                let g1 = self.medium(self.mat(material1)?, idx, None);
                let g2 = self.medium(self.mat(material2)?, idx, None);
                let c1 = self.coating(coating1, true)?;
                let c3 = self.coating(coating3, false)?;
                self.lens_surfaces(idx, &frame, &name, a, &[(s1, z1, c1), (s2, z2, ResolvedCoating::None), (s3, z3, c3)], &[g1, g2]);
                radius = (a * a + (tot / 2.0 + max_sag(a)).powi(2)).sqrt();
            }
            ElementKind::Mirror { diameter_mm, thickness_mm, substrate, radius_mm, conic, decenter_mm, coating, back_coating } => {
                let a = diameter_mm / 2.0;
                let (dx, dy) = (decenter_mm[0], decenter_mm[1]);
                let s1 = Shape::conic(*radius_mm, *conic, vec![], false);
                let s2 = Shape::Plane;
                check_edge(&s1, 0.0, &s2, *thickness_mm, a, dx, dy)?;
                let g = self.medium(self.mat(substrate)?, idx, None);
                let c1 = self.coating(coating, true)?;
                let c2 = self.coating(back_coating, false)?;
                let at = |z: f64| Frame { origin: frame.to_world_point(Vec3::new(0.0, 0.0, z)), rot: frame.rot };
                self.push_surface(Surface { elem: idx, frame: at(0.0), shape: s1.clone(), bound: Bound::Circle { r: a, cx: dx, cy: dy }, kind: SurfKind::Interface { m_neg: AMBIENT, m_pos: g, coating: c1 }, name: sname("mirror face") });
                self.push_surface(Surface { elem: idx, frame: at(*thickness_mm), shape: s2.clone(), bound: Bound::Circle { r: a, cx: dx, cy: dy }, kind: SurfKind::Interface { m_neg: g, m_pos: AMBIENT, coating: c2 }, name: sname("back face") });
                self.push_surface(Surface {
                    elem: idx,
                    frame,
                    shape: Shape::Cylinder { radius: a, cx: dx, cy: dy },
                    bound: Bound::Between { front: s1, z_front: 0.0, back: s2, z_back: *thickness_mm },
                    kind: SurfKind::Absorber,
                    name: sname("edge (ground, absorbing)"),
                });
                radius = (a + dx.hypot(dy)).hypot(thickness_mm + max_sag(a + dx.hypot(dy)));
            }
            ElementKind::Prism { apex_angle_deg, leg_mm, height_mm, material, coating } => {
                let half = apex_angle_deg.to_radians() / 2.0;
                let l = *leg_mm;
                let xa = 2.0 / 3.0 * l * half.cos();
                let apex = Vec3::new(xa, 0.0, 0.0);
                let b1 = Vec3::new(xa - l * half.cos(), 0.0, -l * half.sin());
                let b2 = Vec3::new(xa - l * half.cos(), 0.0, l * half.sin());
                let hh = height_mm / 2.0;
                let face = |p: Vec3, q: Vec3| {
                    let e = q - p;
                    let mut n = Vec3::new(e.z, 0.0, -e.x).normalize();
                    let mid = (p + q) * 0.5;
                    if n.dot(mid) < 0.0 {
                        n = -n;
                    }
                    (mid, n)
                };
                let planes = vec![face(apex, b1), face(apex, b2), face(b1, b2), (Vec3::new(0.0, hh, 0.0), Vec3::Y), (Vec3::new(0.0, -hh, 0.0), -Vec3::Y)];
                let g = self.medium(self.mat(material)?, idx, None);
                let names = ["face A (entrance side)", "face B", "base", "top (ground)", "bottom (ground)"];
                for (i, (p, n)) in planes.iter().enumerate() {
                    let sf = frame_with_normal(&frame, *p, *n);
                    let bound = hull_in_surface(&planes, i, &frame, &sf);
                    let kind = if i < 3 {
                        SurfKind::Interface { m_neg: g, m_pos: AMBIENT, coating: self.coating(coating, false)? }
                    } else {
                        SurfKind::Absorber
                    };
                    self.push_surface(Surface { elem: idx, frame: sf, shape: Shape::Plane, bound, kind, name: sname(names[i]) });
                }
                radius = l.hypot(hh) + 1.0;
            }
            ElementKind::BeamsplitterCube { size_mm, material, coating, face_coating } => {
                let h = size_mm / 2.0;
                let planes = box_planes(h, h, -h, h);
                let g = self.medium(self.mat(material)?, idx, None);
                for (i, (p, n)) in planes.iter().enumerate() {
                    let sf = frame_with_normal(&frame, *p, *n);
                    let bound = hull_in_surface(&planes, i, &frame, &sf);
                    let kind = SurfKind::Interface { m_neg: g, m_pos: AMBIENT, coating: self.coating(face_coating, false)? };
                    self.push_surface(Surface { elem: idx, frame: sf, shape: Shape::Plane, bound, kind, name: sname(&format!("face {}", i + 1)) });
                }
                let dn = Vec3::new(-1.0, 0.0, 1.0).normalize(); // light along +z arrives from the neg side
                let sf = frame_with_normal(&frame, Vec3::ZERO, dn);
                let bound = hull_in_surface(&planes, usize::MAX, &frame, &sf);
                let kind = SurfKind::Interface { m_neg: g, m_pos: g, coating: self.coating(coating, true)? };
                self.push_surface(Surface { elem: idx, frame: sf, shape: Shape::Plane, bound, kind, name: sname("coated diagonal") });
                radius = h * 3f64.sqrt() + 0.5;
            }
            ElementKind::BeamDisplacer { width_mm, height_mm, length_mm, material, axis_deg, coating } => {
                let a = axis_deg.to_radians();
                let ax = frame.to_world_dir(Vec3::new(a.sin(), 0.0, a.cos()));
                radius = self.crystal_box(idx, &frame, &name, *width_mm, *height_mm, *length_mm, material, ax, coating)?;
            }
            ElementKind::NonlinearCrystal { width_mm, height_mm, length_mm, material, theta_deg, axis_azimuth_deg, coating, .. } => {
                let (t, p) = (theta_deg.to_radians(), axis_azimuth_deg.to_radians());
                let ax = frame.to_world_dir(Vec3::new(t.sin() * p.cos(), t.sin() * p.sin(), t.cos()));
                let m = self.mat(material)?;
                if m.extraordinary.is_none() {
                    return Err(format!("'{material}' is not a uniaxial crystal"));
                }
                radius = self.crystal_box(idx, &frame, &name, *width_mm, *height_mm, *length_mm, material, ax, coating)?;
            }
            ElementKind::Grating { width_mm, height_mm, lines_per_mm, reflective, model, efficiency_scale } => {
                let eff = match model {
                    GratingModel::Table { orders } => GratingEff::Table(orders.clone()),
                    GratingModel::Sinusoidal { depth_nm, max_order } => GratingEff::Sinusoidal { depth_um: depth_nm * 1e-3, max_order: *max_order, n_sub: self.mat("Fused Silica")? },
                    GratingModel::Blazed { blaze_nm, max_order } => GratingEff::Blazed { blaze_um: blaze_nm * 1e-3, max_order: *max_order },
                };
                self.push_surface(Surface {
                    elem: idx,
                    frame,
                    shape: Shape::Plane,
                    bound: Bound::Rect { hx: width_mm / 2.0, hy: height_mm / 2.0, cx: 0.0, cy: 0.0 },
                    kind: SurfKind::Grating { lines_per_mm: *lines_per_mm, reflective: *reflective, eff, scale: *efficiency_scale },
                    name: sname("grating"),
                });
                radius = width_mm.hypot(*height_mm) / 2.0 + 0.5;
            }
            ElementKind::Waveplate { diameter_mm, thickness_mm, material, axis_deg, coating } => {
                let m = self.mat(material)?;
                if !m.is_birefringent() {
                    self.world.warnings.push(format!("{name}: material '{material}' is isotropic, the plate will not retard"));
                }
                let a = diameter_mm / 2.0;
                let ax = frame.to_world_dir(Vec3::new(axis_deg.to_radians().cos(), axis_deg.to_radians().sin(), 0.0));
                let g = self.medium(m, idx, Some(ax));
                let c1 = self.coating(coating, true)?;
                let c2 = self.coating(coating, false)?;
                let t = *thickness_mm;
                self.lens_surfaces(idx, &frame, &name, a, &[(Shape::Plane, -t / 2.0, c1), (Shape::Plane, t / 2.0, c2)], &[g]);
                radius = a.hypot(t);
            }
            ElementKind::Polarizer { diameter_mm, axis_deg, transmission, extinction_ratio } => {
                let ax = Vec3::new(axis_deg.to_radians().cos(), axis_deg.to_radians().sin(), 0.0);
                self.push_surface(Surface {
                    elem: idx,
                    frame,
                    shape: Shape::Plane,
                    bound: Bound::Circle { r: diameter_mm / 2.0, cx: 0.0, cy: 0.0 },
                    kind: SurfKind::Polarizer { axis_local: ax, t_pass: *transmission, t_block: transmission / extinction_ratio.max(1.0) },
                    name: sname("polariser"),
                });
                radius = diameter_mm / 2.0 + 0.5;
            }
            ElementKind::Aperture { outer_mm, hole } => {
                let hole_b = match hole {
                    Hole::Circle { diameter_mm } => Bound::Circle { r: diameter_mm / 2.0, cx: 0.0, cy: 0.0 },
                    Hole::Rect { width_mm, height_mm } => Bound::Rect { hx: width_mm / 2.0, hy: height_mm / 2.0, cx: 0.0, cy: 0.0 },
                };
                self.push_surface(Surface {
                    elem: idx,
                    frame,
                    shape: Shape::Plane,
                    bound: Bound::Ring { outer: Box::new(Bound::Rect { hx: outer_mm / 2.0, hy: outer_mm / 2.0, cx: 0.0, cy: 0.0 }), hole: Box::new(hole_b) },
                    kind: SurfKind::Absorber,
                    name: sname("blade"),
                });
                radius = outer_mm / 2.0 * 1.5;
            }
            ElementKind::BeamDump { width_mm, height_mm, depth_mm, thermal_material, thermal, convection_w_m2k, ambient_c, duration_s } => {
                let planes = box_planes(width_mm / 2.0, height_mm / 2.0, 0.0, *depth_mm);
                for (i, (p, n)) in planes.iter().enumerate() {
                    let sf = frame_with_normal(&frame, *p, *n);
                    let bound = hull_in_surface(&planes, i, &frame, &sf);
                    self.push_surface(Surface { elem: idx, frame: sf, shape: Shape::Plane, bound, kind: SurfKind::Absorber, name: sname("absorbing surface") });
                }
                let th = match thermal {
                    Some(t) => t.clone(),
                    None => material::thermal_catalog()
                        .into_iter()
                        .find(|(n, _, _)| n.eq_ignore_ascii_case(thermal_material))
                        .map(|(_, t, _)| t)
                        .or_else(|| self.mats.get(&thermal_material.to_lowercase()).and_then(|m| m.thermal.clone()))
                        .ok_or_else(|| format!("no thermal data for '{thermal_material}'"))?,
                };
                let (w, h, d) = (width_mm * 1e-3, height_mm * 1e-3, depth_mm * 1e-3);
                self.world.dumps.push(DumpDef {
                    scene_index: idx,
                    id: e.id.clone(),
                    thermal: th,
                    material_name: thermal_material.clone(),
                    volume_m3: w * h * d,
                    area_m2: 2.0 * (w * h + w * d + h * d),
                    front_area_m2: w * h,
                    h: *convection_w_m2k,
                    ambient_c: *ambient_c,
                    duration_s: *duration_s,
                });
                radius = (width_mm.powi(2) + height_mm.powi(2) + depth_mm.powi(2)).sqrt();
            }
            ElementKind::BeamTube { inner_diameter_mm, wall_mm, segments, tolerance_mm } => {
                crate::tube::validate(*inner_diameter_mm, *wall_mm, segments)?;
                crate::tube::check_budget(*inner_diameter_mm, *wall_mm, segments, *tolerance_mm)?;
                let ro = inner_diameter_mm / 2.0 + wall_mm;
                let tris = crate::tube::triangles(*inner_diameter_mm, *wall_mm, segments, *tolerance_mm);
                let mesh = Mesh::from_tris("wall", tris)?;
                radius = mesh.center.norm() + mesh.radius;
                self.world.meshes.push(MeshInst { elem: idx, frame, mesh: std::sync::Arc::new(mesh) });
                mesh_ids.push(self.world.meshes.len() - 1);
                let stations = crate::tube::stations(segments, ro, *tolerance_mm);
                self.world.tubes.push(TubeDef { scene_index: idx, id: e.id.clone(), length_mm: stations.last().unwrap().s, pieces: crate::tube::pieces(segments), inner_r: inner_diameter_mm / 2.0 });
            }
            ElementKind::Assembly { surfaces, meshes, .. } => {
                if surfaces.is_empty() && meshes.is_empty() {
                    return Err("imported part has neither optical surfaces nor meshes".into());
                }
                if !surfaces.is_empty() {
                    radius = self.assembly(idx, &frame, &name, surfaces)?;
                }
                for m in meshes.iter().filter(|m| m.role == "absorber") {
                    let mesh = Mesh::new(&m.name, &m.positions, &m.indices)?;
                    radius = radius.max(mesh.center.norm() + mesh.radius);
                    self.world.meshes.push(MeshInst { elem: idx, frame, mesh: std::sync::Arc::new(mesh) });
                    mesh_ids.push(self.world.meshes.len() - 1);
                }
            }
            ElementKind::Detector { width_mm, height_mm, nx, ny, transparent, wave } => {
                let det = self.world.detectors.len();
                self.world.detectors.push(DetectorDef { scene_index: idx, id: e.id.clone(), frame, width: *width_mm, height: *height_mm, nx: (*nx).clamp(1, 2048), ny: (*ny).clamp(1, 2048), wave: *wave });
                self.push_surface(Surface {
                    elem: idx,
                    frame,
                    shape: Shape::Plane,
                    bound: Bound::Rect { hx: width_mm / 2.0, hy: height_mm / 2.0, cx: 0.0, cy: 0.0 },
                    kind: SurfKind::Detector { det, transparent: *transparent },
                    name: sname("detector"),
                });
                radius = width_mm.hypot(*height_mm) / 2.0 + 0.5;
            }
        }
        self.world.elements.push(ElemInfo {
            scene_index: idx,
            id: e.id.clone(),
            name,
            center: frame.origin,
            radius: radius * 1.05 + 0.1,
            surfaces: first..self.world.surfaces.len(),
            frame,
            meshes: mesh_ids,
        });
        self.world.elem_of[idx] = Some(self.world.elements.len() - 1);
        Ok(())
    }

    /// Imported sequential prescription: arbitrary glass/air sequence along local z.
    /// Each contiguous glass run gets an absorbing edge cylinder. Returns a bounding radius.
    fn assembly(&mut self, idx: usize, frame: &Frame, name: &str, surfs: &[StackSurface]) -> Result<f64, String> {
        if surfs.is_empty() {
            return Err("prescription has no surfaces".into());
        }
        for w in surfs.windows(2) {
            if w[1].z_mm < w[0].z_mm - 1e-12 {
                return Err("surfaces must be ordered along +z (folded prescriptions with negative thickness are not supported)".into());
            }
        }
        if surfs.last().unwrap().material_after.is_some() && !surfs.last().unwrap().mirror {
            return Err("prescription ends inside a material".into());
        }
        let shapes: Vec<Shape> = surfs.iter().map(|s| Shape::general(s.radius_mm, s.conic, s.asph.clone(), s.odd_asph.clone(), s.qbfs.clone(), false)).collect();
        let mut after: Vec<MediumId> = vec![];
        for s in surfs {
            let m = match (&s.material_after, s.mirror) {
                (Some(mat), false) => self.medium(self.mat(mat)?, idx, None),
                _ => AMBIENT,
            };
            after.push(m);
        }
        let mut radius: f64 = 1.0;
        for (i, s) in surfs.iter().enumerate() {
            let m_neg = if i == 0 { AMBIENT } else { after[i - 1] };
            let m_pos = after[i];
            let coating = if s.mirror && matches!(s.coating, Coating::None) {
                ResolvedCoating::Ideal { r: 1.0, a: 0.0 }
            } else {
                self.coating(&s.coating, m_neg == AMBIENT)?
            };
            let sd = s.semi_diameter_mm;
            if !shapes[i].sag(sd, 0.0).is_finite() {
                return Err(format!("surface {}: semi-diameter {sd} mm exceeds the radius of curvature", i + 1));
            }
            self.push_surface(Surface {
                elem: idx,
                frame: Frame { origin: frame.to_world_point(Vec3::new(0.0, 0.0, s.z_mm)), rot: frame.rot },
                shape: shapes[i].clone(),
                bound: Bound::Circle { r: sd, cx: 0.0, cy: 0.0 },
                kind: SurfKind::Interface { m_neg, m_pos, coating },
                name: format!("{name}: surface {}{}", i + 1, if s.comment.trim().is_empty() { String::new() } else { format!(" ({})", s.comment.trim()) }),
            });
            radius = radius.max(sd.hypot(s.z_mm.abs() + sd));
        }
        // glass runs → edges
        let mut i = 0;
        while i < surfs.len() {
            if after[i] == AMBIENT {
                i += 1;
                continue;
            }
            let a = i;
            let mut b = i + 1;
            while b < surfs.len() && after[b] != AMBIENT {
                b += 1;
            }
            if b >= surfs.len() {
                break;
            }
            let rr = surfs[a..=b].iter().map(|s| s.semi_diameter_mm).fold(0.0, f64::max);
            let (fa, fb) = (shapes[a].sag(rr, 0.0), shapes[b].sag(rr, 0.0));
            if fa.is_finite() && fb.is_finite() && surfs[b].z_mm + fb - (surfs[a].z_mm + fa) <= 0.0 {
                return Err(format!("surfaces {}–{}: edge thickness ≤ 0", a + 1, b + 1));
            }
            self.push_surface(Surface {
                elem: idx,
                frame: *frame,
                shape: Shape::Cylinder { radius: rr, cx: 0.0, cy: 0.0 },
                bound: Bound::Between { front: shapes[a].clone(), z_front: surfs[a].z_mm, back: shapes[b].clone(), z_back: surfs[b].z_mm },
                kind: SurfKind::Absorber,
                name: format!("{name}: edge (ground, absorbing)"),
            });
            // flat absorbing annuli where a surface is smaller than the run's edge radius
            for k in a..=b {
                let sd = surfs[k].semi_diameter_mm;
                if sd < rr - 1e-6 {
                    let z = surfs[k].z_mm + shapes[k].sag(sd, 0.0);
                    self.push_surface(Surface {
                        elem: idx,
                        frame: Frame { origin: frame.to_world_point(Vec3::new(0.0, 0.0, z)), rot: frame.rot },
                        shape: Shape::Plane,
                        bound: Bound::Ring { outer: Box::new(Bound::Circle { r: rr, cx: 0.0, cy: 0.0 }), hole: Box::new(Bound::Circle { r: sd, cx: 0.0, cy: 0.0 }) },
                        kind: SurfKind::Absorber,
                        name: format!("{name}: bevel outside clear aperture of surface {}", k + 1),
                    });
                }
            }
            i = b + 1;
        }
        Ok(radius)
    }

    /// Rectangular uniaxial crystal along local z (entry face at −L/2) with double refraction;
    /// the four side faces are ground (absorbing).
    #[allow(clippy::too_many_arguments)]
    fn crystal_box(&mut self, idx: usize, frame: &Frame, name: &str, w: f64, h: f64, l: f64, material: &str, axis_world: Vec3, coating: &Coating) -> Result<f64, String> {
        let m = self.mat(material)?;
        if m.extraordinary.is_none() {
            self.world.warnings.push(format!("{name}: '{material}' is isotropic — no double refraction"));
        }
        let g = self.medium(m, idx, Some(axis_world.normalize()));
        self.world.media[g].double_refraction = true;
        let planes = box_planes(w / 2.0, h / 2.0, -l / 2.0, l / 2.0);
        let names = ["entry face", "exit face", "side", "side", "top", "bottom"];
        for (i, (p, n)) in planes.iter().enumerate() {
            let sf = frame_with_normal(frame, *p, *n);
            let bound = hull_in_surface(&planes, i, frame, &sf);
            let kind = if i < 2 { SurfKind::Interface { m_neg: g, m_pos: AMBIENT, coating: self.coating(coating, false)? } } else { SurfKind::Absorber };
            self.push_surface(Surface { elem: idx, frame: sf, shape: Shape::Plane, bound, kind, name: format!("{name}: {}", names[i]) });
        }
        Ok((w * w + h * h + l * l).sqrt() / 2.0 + 0.5)
    }

    /// Sequence of coaxial sag surfaces separated by media, plus an absorbing edge cylinder.
    fn lens_surfaces(&mut self, idx: usize, frame: &Frame, name: &str, a: f64, surfs: &[(Shape, f64, ResolvedCoating)], media: &[MediumId]) {
        let n = surfs.len();
        for (i, (s, z, coat)) in surfs.iter().enumerate() {
            let m_neg = if i == 0 { AMBIENT } else { media[i - 1] };
            let m_pos = if i == n - 1 { AMBIENT } else { media[i] };
            self.push_surface(Surface {
                elem: idx,
                frame: Frame { origin: frame.to_world_point(Vec3::new(0.0, 0.0, *z)), rot: frame.rot },
                shape: s.clone(),
                bound: Bound::Circle { r: a, cx: 0.0, cy: 0.0 },
                kind: SurfKind::Interface { m_neg, m_pos, coating: coat.clone() },
                name: format!("{name}: surface {}", i + 1),
            });
        }
        let (sf, zf) = (&surfs[0].0, surfs[0].1);
        let (sb, zb) = (&surfs[n - 1].0, surfs[n - 1].1);
        self.push_surface(Surface {
            elem: idx,
            frame: *frame,
            shape: Shape::Cylinder { radius: a, cx: 0.0, cy: 0.0 },
            bound: Bound::Between { front: sf.clone(), z_front: zf, back: sb.clone(), z_back: zb },
            kind: SurfKind::Absorber,
            name: format!("{name}: edge (ground, absorbing)"),
        });
    }
}

fn max_sag(a: f64) -> f64 {
    a // conservative: |sag| ≤ aperture radius for any valid sphere
}

fn check_edge(s1: &Shape, z1: f64, s2: &Shape, z2: f64, a: f64, dx: f64, dy: f64) -> Result<(), String> {
    for k in 0..16 {
        let phi = k as f64 * std::f64::consts::PI / 8.0;
        let (x, y) = (dx + a * phi.cos(), dy + a * phi.sin());
        let (f, b) = (s1.sag(x, y), s2.sag(x, y));
        if !f.is_finite() || !b.is_finite() {
            return Err("aperture larger than the surface's radius of curvature allows".into());
        }
        if z2 + b - (z1 + f) <= 0.0 {
            return Err(format!("edge thickness ≤ 0 at the rim ({:.3} mm); increase thickness or reduce diameter", z2 + b - (z1 + f)));
        }
    }
    Ok(())
}

/// Six half-spaces of an axis-aligned box: |x| ≤ hx, |y| ≤ hy, z ∈ [z0, z1].
fn box_planes(hx: f64, hy: f64, z0: f64, z1: f64) -> Vec<(Vec3, Vec3)> {
    let zc = 0.5 * (z0 + z1);
    vec![
        (Vec3::new(0.0, 0.0, z0), -Vec3::Z),
        (Vec3::new(0.0, 0.0, z1), Vec3::Z),
        (Vec3::new(hx, 0.0, zc), Vec3::X),
        (Vec3::new(-hx, 0.0, zc), -Vec3::X),
        (Vec3::new(0.0, hy, zc), Vec3::Y),
        (Vec3::new(0.0, -hy, zc), -Vec3::Y),
    ]
}

fn jones(p: &Polarization) -> Option<[C64; 2]> {
    let s = std::f64::consts::FRAC_1_SQRT_2;
    match p {
        Polarization::Unpolarized => None,
        Polarization::Linear { angle_deg } => {
            let a = angle_deg.to_radians();
            Some([c(a.cos(), 0.0), c(a.sin(), 0.0)])
        }
        Polarization::Circular { right } => Some([c(s, 0.0), c(0.0, if *right { -s } else { s })]),
        Polarization::Jones { j } => {
            let n = (j.iter().map(|v| v * v).sum::<f64>()).sqrt().max(1e-300);
            Some([c(j[0] / n, j[1] / n), c(j[2] / n, j[3] / n)])
        }
    }
}

/// Parse a stack formula such as "(HL)^8 H", "0.5L H 0.5L", "2(HL)^3" → [(symbol, QW multiple)].
const MAX_STACK_LAYERS: usize = 10_000;

pub fn parse_stack(f: &str) -> Result<Vec<(char, f64)>, String> {
    fn parse_seq(ch: &[char], i: &mut usize, depth: usize) -> Result<Vec<(char, f64)>, String> {
        let mut out = vec![];
        while *i < ch.len() {
            let cc = ch[*i];
            if cc.is_whitespace() {
                *i += 1;
                continue;
            }
            if cc == ')' {
                if depth == 0 {
                    return Err("unbalanced ')'".into());
                }
                return Ok(out);
            }
            // optional numeric multiplier
            let start = *i;
            while *i < ch.len() && (ch[*i].is_ascii_digit() || ch[*i] == '.') {
                *i += 1;
            }
            let mult: f64 = if *i > start { ch[start..*i].iter().collect::<String>().parse().map_err(|_| "bad number")? } else { 1.0 };
            if *i >= ch.len() {
                return Err("formula ends after a number".into());
            }
            let mut group = match ch[*i].to_ascii_uppercase() {
                '(' => {
                    *i += 1;
                    let g = parse_seq(ch, i, depth + 1)?;
                    if *i >= ch.len() || ch[*i] != ')' {
                        return Err("missing ')'".into());
                    }
                    *i += 1;
                    g
                }
                s @ ('H' | 'L' | 'M') => {
                    *i += 1;
                    vec![(s, 1.0)]
                }
                o => return Err(format!("unexpected '{o}' in stack formula")),
            };
            for g in group.iter_mut() {
                g.1 *= mult;
            }
            if *i < ch.len() && ch[*i] == '^' {
                *i += 1;
                let s = *i;
                while *i < ch.len() && ch[*i].is_ascii_digit() {
                    *i += 1;
                }
                let n: usize = ch[s..*i].iter().collect::<String>().parse().map_err(|_| "bad repeat count")?;
                // real coatings have at most a few hundred layers; refuse absurd repeats before
                // allocating them (a huge count would abort the process on allocation failure)
                if group.len().saturating_mul(n).saturating_add(out.len()) > MAX_STACK_LAYERS {
                    return Err(format!("stack formula expands to more than {MAX_STACK_LAYERS} layers"));
                }
                let g = group.clone();
                for _ in 1..n {
                    group.extend(g.iter().cloned());
                }
                if n == 0 {
                    group.clear();
                }
            }
            out.extend(group);
        }
        if depth > 0 {
            return Err("missing ')'".into());
        }
        Ok(out)
    }
    let ch: Vec<char> = f.chars().collect();
    let mut i = 0;
    parse_seq(&ch, &mut i, 0)
}

/// Reflectance/transmittance of a coating on a substrate vs wavelength, for the coating
/// designer: returns rows [λ nm, Rs, Rp, Ts, Tp].
pub fn coating_curve(scene_materials: &[Material], ambient: &str, coating: &Coating, substrate: &str, aoi_deg: f64, min_nm: f64, max_nm: f64, n: usize) -> Result<Vec<[f64; 5]>, String> {
    let scene = Scene { ambient: ambient.into(), materials: scene_materials.to_vec(), elements: vec![], settings: Default::default() };
    let mut mats: HashMap<String, Material> = HashMap::new();
    for m in material::catalog().into_iter().chain(scene_materials.iter().cloned()) {
        mats.insert(m.name.to_lowercase(), m);
    }
    let amb = mats.get(&ambient.to_lowercase()).cloned().ok_or("unknown ambient")?;
    let b = Builder {
        scene: &scene,
        mats,
        world: World { media: vec![Medium { mat: amb.clone(), owner: None, optic_axis: None, double_refraction: false }], surfaces: vec![], elements: vec![], sources: vec![], detectors: vec![], dumps: vec![], meshes: vec![], tubes: vec![], elem_of: vec![], conversions: vec![], warnings: vec![], bvh: Default::default() },
    };
    let rc = b.coating(coating, true)?;
    let sub = b.mat(substrate)?;
    let n = n.clamp(2, 5000);
    Ok((0..n)
        .map(|i| {
            let wl_nm = min_nm + (max_nm - min_nm) * i as f64 / (n - 1) as f64;
            let wl = wl_nm * 1e-3;
            let f = rc.compute(amb.index(wl), sub.index(wl), aoi_deg.to_radians().cos(), wl, true);
            [wl_nm, f.big_rs, f.big_rp, f.big_ts, f.big_tp]
        })
        .collect())
}
