//! Ghost-focus analysis against hand calculations.
//!
//! Geometry: a Gaussian beam (w = 0.3 mm, waist on the first lens face) meets a plano-convex
//! lens flat side first (r1 = ∞, r2 = −R). The back surface, seen from inside the glass, is a
//! concave mirror of focal length R/2; its ghost focuses back toward the source, inside the
//! glass or in air. The expected waist follows from the complex beam parameter q through
//! flat interfaces (q → q·n₂/n₁), propagation (q → q + d) and the mirror (1/q → 1/q − 2/R).
//! With w = 0.3 mm the spherical aberration of this f/17 ghost is negligible (< 10⁻⁴ of w²).
//! Ghost power fraction (1 − R_F)²·R_F (uncoated, normal incidence).
//!
//! The aberration term itself is validated on a spherical mirror against the exact transverse
//! ray aberration TA(h) = (R/(2 cos α) − R/2)·tan 2α, sin α = h/R.

use engine::material::find;
use num_complex::Complex64 as C;
use engine::scene::Scene;
use serde_json::{Value, json};
use std::f64::consts::PI;

const W_IN: f64 = 0.3;
const R: f64 = 20.0;
const LENS_X: f64 = 100.0;

fn approx(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: got {a}, expected {b} ± {tol}");
}

/// Waist of the back-surface ghost: (distance from the face it exits/the mirror, w0, in glass?)
/// for a lens of thickness `ct`, glass index `ng`, ambient index `na`, input waist on face 1.
fn ghost_waist(ct: f64, ng: f64, na: f64) -> (f64, f64, bool) {
    let l0 = 1.064e-3;
    let zr = |n: f64, w: f64| PI * n * w * w / l0;
    let q0 = C::new(0.0, zr(na, W_IN));
    let q2 = q0 * (ng / na) + ct; // into glass, to the back surface
    let q3 = 1.0 / (1.0 / q2 - 2.0 / R); // concave mirror R (seen from inside)
    let w0 = |q: C, n: f64| (l0 * q.im / (PI * n)).sqrt();
    if -q3.re < ct {
        return (-q3.re, w0(q3, ng), true); // waist inside, measured from the back vertex
    }
    let q5 = (q3 + ct) * (na / ng); // back through the glass and out of the flat face
    (-q5.re, w0(q5, na), false)
}

fn laser(emission: Value) -> Value {
    json!({ "id": "L", "name": "L", "position": [0.0, 0.0, 0.0], "kind": "laser_source", "power_w": 1.0,
            "spectrum": { "kind": "monochromatic", "wl_nm": 1064.0 }, "waist_mm": [W_IN, W_IN], "waist_z_mm": [LENS_X - 2.5, LENS_X - 2.5],
            "m2": [1.0, 1.0], "polarization": {"type": "linear", "angle_deg": 0.0}, "emission": emission })
}

fn lens(material: &str, ct: f64, lidt: Value) -> Value {
    json!({ "id": "G", "name": "G", "position": [LENS_X, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4, "center_thickness_mm": ct,
            "material": material, "r1_mm": 1e30, "r2_mm": -R, "lidt": lidt })
}

fn sim(ambient: &str, els: Value, ghost: Value) -> engine::SimResult {
    let s: Scene = serde_json::from_value(json!({ "ambient": ambient, "elements": els,
        "settings": { "rays_per_source": 2000, "wave": {"enabled": false}, "caustic_step_mm": 0.05, "ghost": ghost } })).unwrap();
    engine::simulate(&s).unwrap()
}

fn fresnel_r(n: f64) -> f64 {
    ((n - 1.0) / (n + 1.0)).powi(2)
}

#[test]
fn back_surface_ghost_focus_in_air() {
    let ct = 5.0;
    let r = sim("Air", json!([laser(json!({"type": "cw"})), lens("N-BK7", ct, Value::Null)]), json!({}));
    let g = &r.safety.ghosts;
    assert!(g.paths_analysed > 0);
    let f = g.foci.iter().filter(|f| f.element_id.is_none() && !f.main_beam && f.is_focus).max_by(|a, b| a.intensity_w_cm2.partial_cmp(&b.intensity_w_cm2).unwrap()).expect("air ghost focus");
    assert!(f.path.contains("(R)"), "path {}", f.path);
    let air = find("Air").unwrap().index(1.064).re;
    let ng = find("N-BK7").unwrap().index(1.064).re;
    let n_rel = ng / air;
    let (d, w0, inside) = ghost_waist(ct, ng, air);
    assert!(!inside);
    approx(f.pos[0], LENS_X - ct / 2.0 - d, 1e-3, "ghost focus position (mm)");
    approx(f.w_major_mm, w0, 0.005 * w0, "ghost waist radius");
    let rf = fresnel_r(n_rel);
    approx(f.power_fraction, (1.0 - rf).powi(2) * rf, 2e-3 * rf, "ghost power fraction");
    approx(f.intensity_w_cm2, 2.0 * (1.0 - rf).powi(2) * rf / (PI * w0 * w0) * 100.0, 0.025 * f.intensity_w_cm2, "ghost peak irradiance");
    assert_eq!(f.level, "ok", "1 W CW is far below air breakdown");
}

#[test]
fn ghost_air_breakdown_is_flagged() {
    // 100 mJ, 8 ns: the ~4 % ghost focused to ~4 µm far exceeds the ns air threshold
    let r = sim("Air", json!([laser(json!({"type": "pulsed", "duration_s": 8e-9, "rep_rate_hz": 10.0})), lens("N-BK7", 5.0, Value::Null)]), json!({}));
    let f = r.safety.ghosts.foci.iter().find(|f| f.element_id.is_none() && !f.main_beam && f.is_focus).unwrap();
    assert_eq!(f.level, "likely");
    assert!(!f.path_points.is_empty(), "flagged path keeps its polyline");
    assert!(r.warnings.iter().any(|w| w.contains("ghost focus in air") && w.contains("AIR BREAKDOWN LIKELY")), "{:?}", r.warnings);
}

#[test]
fn bulk_ghost_focus_threshold_and_seeding() {
    // CT = 15 > R/2: the ghost focuses 10 mm before the back vertex, inside fused silica
    let ct = 15.0;
    let n = find("Fused Silica").unwrap().index(1.064).re;
    let air = find("Air").unwrap().index(1.064).re;
    let rf = fresnel_r(n / air);
    // waist in glass from the q parameter; choose the energy so that I ≈ 2 × (475 GW/cm² / 4)
    let (d, w0, inside) = ghost_waist(ct, n, air);
    assert!(inside);
    let tau = 8e-9;
    let k_gauss = 2.0 * (2f64.ln() / PI).sqrt();
    let i_target = 2.0 * 4.75e11 / 4.0;
    let p_peak = i_target * PI * w0 * w0 / (2.0 * rf * (1.0 - rf) * 100.0);
    let energy = p_peak * tau / k_gauss;
    let mk = |slm: bool, lidt: Value| {
        let mut l = laser(json!({"type": "pulsed", "duration_s": tau, "rep_rate_hz": 10.0, "single_longitudinal_mode": slm}));
        l["waist_z_mm"] = json!([LENS_X - ct / 2.0, LENS_X - ct / 2.0]);
        l["power_w"] = json!(energy * 10.0);
        sim("Air", json!([l, lens("Fused Silica", ct, lidt)]), json!({}))
    };
    let pick = |r: &engine::SimResult| r.safety.ghosts.foci.iter().find(|f| f.element_id.as_deref() == Some("G") && f.is_focus && !f.main_beam).cloned().expect("bulk ghost focus");
    // multimode: threshold 475/4 GW/cm² → ratio ≈ 2
    let f = pick(&mk(false, Value::Null));
    approx(f.pos[0], LENS_X + ct / 2.0 - d, 1e-3, "bulk ghost focus position");
    approx(f.threshold_w_cm2.unwrap(), 4.75e11 / 4.0, 1.0, "multimode bulk threshold");
    approx(f.ratio.unwrap(), 2.0, 0.02, "ratio to threshold");
    assert_eq!(f.level, "damage likely");
    // seeded: intrinsic threshold, ratio ≈ 0.5 → caution
    let f = pick(&mk(true, Value::Null));
    approx(f.threshold_w_cm2.unwrap(), 4.75e11, 1.0, "SLM bulk threshold");
    approx(f.ratio.unwrap(), 0.5, 0.005, "ratio (SLM)");
    // element override replaces the material value
    let f = pick(&mk(true, json!({ "bulk": { "intensity_w_cm2": 1e12, "pulse_s": 8e-9, "wl_nm": 1064.0, "slm": true } })));
    approx(f.threshold_w_cm2.unwrap(), 1e12, 1.0, "override");
    assert!(f.note.starts_with("element override"));
}

#[test]
fn bulk_without_data_warns_without_verdict() {
    let mut l = laser(json!({"type": "pulsed", "duration_s": 8e-9, "rep_rate_hz": 10.0}));
    l["power_w"] = json!(1.0);
    let r = sim("Air", json!([l, lens("CaF2", 15.0, Value::Null)]), json!({}));
    let f = r.safety.ghosts.foci.iter().find(|f| f.element_id.as_deref() == Some("G") && f.is_focus).unwrap();
    assert_eq!(f.level, "unchecked");
    assert!(f.ratio.is_none());
    assert!(r.warnings.iter().any(|w| w.contains("no bulk damage threshold for CaF2")), "{:?}", r.warnings);
}

#[test]
fn cutoff_limits_paths() {
    let els = json!([laser(json!({"type": "cw"})), lens("N-BK7", 5.0, Value::Null)]);
    let all = sim("Air", els.clone(), json!({ "min_power": 1e-6, "max_paths": 256 }));
    let few = sim("Air", els, json!({ "min_power": 0.1, "max_paths": 32 }));
    assert!(all.safety.ghosts.paths_analysed > 2, "{}", all.safety.ghosts.paths_analysed);
    assert_eq!(few.safety.ghosts.paths_analysed, 0, "only the main beam carries > 10 %");
}

#[test]
fn main_caustic_runs_up_to_a_blocking_wall() {
    // f ≈ 50 mm lens; the beam focuses inside a guard tube whose mitred corner (no mirror)
    // stops it. The caustic must extend to the wall so the air focus is checked.
    let mut l = laser(json!({"type": "pulsed", "duration_s": 8e-9, "rep_rate_hz": 10.0}));
    l["power_w"] = json!(1.0);
    let lens = json!({ "id": "F", "name": "F", "position": [LENS_X, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4, "center_thickness_mm": 4.0,
        "material": "N-BK7", "r1_mm": 25.8, "r2_mm": 1e30 });
    let tube = json!({ "id": "T", "name": "Tube", "position": [120.0, 0.0, 0.0], "kind": "beam_tube", "inner_diameter_mm": 25.0, "wall_mm": 2.0,
        "segments": [{"type": "straight", "length_mm": 100.0}, {"type": "bend", "radius_mm": 0.0, "angle_deg": 90.0, "toward_deg": 0.0}, {"type": "straight", "length_mm": 50.0}] });
    let r = sim("Air", json!([l, lens, tube]), json!({}));
    let c = &r.caustics[0];
    assert!(c.terminated_by.starts_with("blocked by"), "{}", c.terminated_by);
    let s_end = c.samples.last().unwrap().s;
    assert!(s_end > 200.0, "caustic ends at s = {s_end}");
    let b = c.breakdown.as_ref().unwrap();
    assert!(b.max_at_pos[0] > 140.0 && b.max_at_pos[0] < 170.0, "air focus found at x = {}", b.max_at_pos[0]);
}

#[test]
fn main_beam_is_not_reported_as_a_ghost() {
    // the main beam ends on a beam dump (absorbing stop): it must not reappear as a ghost path
    let dump = json!({ "id": "B", "name": "B", "position": [300.0, 0.0, 0.0], "kind": "beam_dump", "width_mm": 50.0, "height_mm": 50.0, "depth_mm": 20.0, "thermal_material": "Aluminium" });
    let r = sim("Air", json!([laser(json!({"type": "cw"})), lens("N-BK7", 5.0, Value::Null), dump]), json!({}));
    assert!(r.safety.ghosts.foci.iter().all(|f| f.main_beam || f.path != "transmitted path"), "{:?}", r.safety.ghosts.foci.iter().map(|f| &f.path).collect::<Vec<_>>());
    // ghost rows start after the path leaves the main beam: they never carry the main power
    let rf = fresnel_r(find("N-BK7").unwrap().index(1.064).re / find("Air").unwrap().index(1.064).re);
    for f in r.safety.ghosts.foci.iter().filter(|f| !f.main_beam) {
        assert!(f.power_fraction < 1.01 * rf, "{} carries {}", f.path, f.power_fraction);
    }
}

#[test]
fn aberration_term_matches_a_spherical_mirror() {
    // Concave spherical mirror |R| = 200 mm (f = 100) in vacuum, beam w = 8 mm with its waist
    // on the mirror (z_R ≈ 190 m: the Gaussian waist sits at the paraxial focus). At the focus
    // the aberration covariance must equal the Gaussian-weighted mean of the exact transverse
    // ray aberration over the fan's disk (ρ ≤ 3σ): σ_x² = ½⟨TA²⟩.
    let rr = 200.0;
    let w = 8.0;
    let els = json!([
        { "id": "L", "name": "L", "position": [0.0, 0.0, 0.0], "kind": "laser_source", "power_w": 1.0,
          "spectrum": { "kind": "monochromatic", "wl_nm": 1064.0 }, "waist_mm": [w, w], "waist_z_mm": [300.0, 300.0], "m2": [1.0, 1.0],
          "polarization": {"type": "linear", "angle_deg": 0.0} },
        { "id": "M", "name": "M", "position": [300.0, 0.0, 0.0], "kind": "mirror", "diameter_mm": 50.8, "thickness_mm": 10.0,
          "substrate": "Fused Silica", "radius_mm": -rr, "coating": {"type": "ideal", "reflectance": 1.0} } ]);
    let s: Scene = serde_json::from_value(json!({ "ambient": "Vacuum", "elements": els, "settings": { "caustic_step_mm": 0.01 } })).unwrap();
    let world = engine::build::build(&s).unwrap();
    let path = engine::gaussian::chief_path(&world, 0, None, 500.0);
    let c = engine::gaussian::caustic_along_aberrated(&world, 0, path, 0.01, 500.0, None);
    // focus: the sample with the smallest Gaussian radius after the reflection
    let f = c.samples.iter().filter(|x| x.pos[0] < 250.0).min_by(|a, b| a.w_major.partial_cmp(&b.w_major).unwrap()).unwrap();
    approx(f.pos[0], 300.0 - rr / 2.0, 0.05, "paraxial focus");
    let wab = f.w_aberrated.expect("aberrated radii")[0];
    let sigma2_code = (wab * wab - f.w_major * f.w_major) / 4.0;
    // reference: numerical ⟨TA²⟩/2 over ρ = r/σ ∈ [0, 3], weight e^{−ρ²/2} ρ dρ
    let sig = w / 2.0;
    let (mut num, mut den) = (0.0, 0.0);
    let n = 20000;
    for i in 0..n {
        let rho = 3.0 * (i as f64 + 0.5) / n as f64;
        let h = rho * sig;
        let a = (h / rr).asin();
        let ta = (rr / (2.0 * a.cos()) - rr / 2.0) * (2.0 * a).tan();
        let wt = (-0.5 * rho * rho).exp() * rho;
        num += wt * ta * ta;
        den += wt;
    }
    let sigma2_ref = 0.5 * num / den;
    approx(sigma2_code, sigma2_ref, 0.01 * sigma2_ref, "aberration variance (mm²)");
    assert!(sigma2_ref > 0.1 * f.w_major * f.w_major, "test must be sensitive: σ² = {sigma2_ref}, w² = {}", f.w_major * f.w_major);
}

#[test]
fn ray_fan_is_clipped_by_a_clear_aperture() {
    // An 8 mm beam (σ = 4 mm) on a Ø10.4 mm mirror: the reflected fraction of the fan's disk
    // (ρ ≤ 3σ) is (1 − e^{−r²/2σ²}) / (1 − e^{−9/2}) with r = 5.2 mm (= 1.3σ, between two of
    // the fan's rings at 0.1σ spacing).
    let els = json!([
        { "id": "L", "name": "L", "position": [0.0, 0.0, 0.0], "kind": "laser_source", "power_w": 1.0,
          "spectrum": { "kind": "monochromatic", "wl_nm": 1064.0 }, "waist_mm": [8.0, 8.0], "waist_z_mm": [300.0, 300.0], "m2": [1.0, 1.0],
          "polarization": {"type": "linear", "angle_deg": 0.0} },
        { "id": "M", "name": "M", "position": [300.0, 0.0, 0.0], "kind": "mirror", "diameter_mm": 10.4, "thickness_mm": 5.0,
          "substrate": "Fused Silica", "radius_mm": -200.0, "coating": {"type": "ideal", "reflectance": 1.0} } ]);
    let s: Scene = serde_json::from_value(json!({ "ambient": "Vacuum", "elements": els })).unwrap();
    let world = engine::build::build(&s).unwrap();
    let path = engine::gaussian::chief_path(&world, 0, None, 500.0);
    let c = engine::gaussian::caustic_along_aberrated(&world, 0, path, 0.1, 500.0, None);
    let f = c.samples.iter().filter(|x| x.pos[0] < 250.0).min_by(|a, b| a.w_major.partial_cmp(&b.w_major).unwrap()).unwrap();
    let expected = (1.0 - (-5.2f64 * 5.2 / 32.0).exp()) / (1.0 - (-4.5f64).exp());
    approx(f.aperture_fraction.unwrap(), expected, 0.005, "fraction passing the Ø10.4 mm mirror");
    approx(f.intensity_aberrated_w_cm2.unwrap() / f.intensity_w_cm2, expected, 0.05, "clipped intensity (no relevant aberration here: slow mirror, clipped beam)");
}
