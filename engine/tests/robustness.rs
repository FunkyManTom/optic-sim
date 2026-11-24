//! Robustness: degenerate or nonsensical input must give a clear error or a clean result —
//! never a panic, a NaN, a hang or an allocation abort (found by fuzzing the API).

use engine::scene::Scene;
use serde_json::{Value, json};

fn laser() -> Value {
    json!({ "id": "L", "name": "L", "position": [0.0, 0.0, 0.0], "kind": "laser_source", "power_w": 1.0, "spectrum": { "kind": "monochromatic", "wl_nm": 1064.0 },
            "waist_mm": [1.0, 1.0], "waist_z_mm": [0.0, 0.0], "m2": [1.0, 1.0] })
}
fn det() -> Value {
    json!({ "id": "D", "name": "D", "position": [100.0, 0.0, 0.0], "kind": "detector", "width_mm": 10.0, "height_mm": 10.0, "nx": 16, "ny": 16 })
}
fn run(els: Value, settings: Value) -> Result<engine::SimResult, String> {
    let mut st = json!({ "rays_per_source": 2000, "wave": { "grid": 64, "max_paths": 4, "realizations": 2 } });
    if let (Some(a), Some(b)) = (st.as_object_mut(), settings.as_object()) {
        for (k, v) in b {
            a.insert(k.clone(), v.clone());
        }
    }
    let s: Scene = serde_json::from_value(json!({ "ambient": "Air", "elements": els, "settings": st })).unwrap();
    engine::simulate(&s)
}
fn expect_err(els: Value, settings: Value, contains: &str) {
    match run(els, settings) {
        Ok(_) => panic!("expected an error containing '{contains}'"),
        Err(e) => assert!(e.contains(contains), "error '{e}' should contain '{contains}'"),
    }
}
/// No NaN anywhere in the serialised result (NaN serialises as null; these keys are optional).
fn assert_clean(r: &engine::SimResult) {
    const OK_NULL: &[&str] = &["breakdown", "generated_by", "coherence_length", "strike_mm", "focal_length", "opd_waves", "threshold_w_cm2", "ratio", "fluence", "element_id", "aoi_air_deg", "d_eff", "phi_opt", "theta", "medium_element", "max_temp_c"];
    fn walk(v: &Value, p: &str, bad: &mut Vec<String>) {
        match v {
            Value::Null if !OK_NULL.iter().any(|k| p.contains(k)) => bad.push(p.to_string()),
            Value::Object(m) => m.iter().for_each(|(k, x)| walk(x, &format!("{p}.{k}"), bad)),
            Value::Array(a) => a.iter().for_each(|x| walk(x, &format!("{p}[]"), bad)),
            _ => {}
        }
    }
    let mut bad = vec![];
    walk(&serde_json::to_value(r).unwrap(), "", &mut bad);
    bad.dedup();
    assert!(bad.is_empty(), "NaN in result at {:?}", &bad[..bad.len().min(5)]);
    assert!(r.accounting.unaccounted_w.abs() <= 1e-9 * r.accounting.launched_w.max(1e-30), "balance");
}

#[test]
fn degenerate_inputs_are_rejected_with_a_message() {
    let mut d = det();
    d["nx"] = json!(0);
    expect_err(json!([laser(), d]), json!({}), "detector pixels");
    let mut d = det();
    d["width_mm"] = json!(0.0);
    expect_err(json!([laser(), d]), json!({}), "width must be > 0");
    let mut l = laser();
    l["spectrum"] = json!({ "kind": "monochromatic", "wl_nm": 0.0 });
    expect_err(json!([l, det()]), json!({}), "wavelength must lie in 1 nm");
    let mut l = laser();
    l["emission"] = json!({ "type": "pulsed", "duration_s": 0.0, "rep_rate_hz": 10.0 });
    expect_err(json!([l, det()]), json!({}), "pulse duration");
    expect_err(json!([laser(), json!({ "id": "G", "name": "G", "position": [50.0, 0.0, 0.0], "kind": "lens", "diameter_mm": 0.0, "center_thickness_mm": 3.0, "material": "N-BK7", "r1_mm": 50.0, "r2_mm": -50.0 })]), json!({}), "diameter must be > 0");
    expect_err(json!([laser(), json!({ "id": "B", "name": "B", "position": [50.0, 0.0, 0.0], "kind": "beam_dump", "width_mm": 0.0, "height_mm": 0.0, "depth_mm": 0.0, "thermal_material": "Copper" })]), json!({}), "width must be > 0");
    expect_err(json!([laser(), laser(), det()]), json!({}), "duplicate element id");
    expect_err(json!([laser(), det()]), json!({ "min_relative_power": -1.0 }), "min relative power");
    expect_err(json!([laser(), det()]), json!({ "wave": { "grid": 3 } }), "wave-optics grid");
    for f in ["(HL)^100000000", "((HL)^999999999"] {
        let m = json!({ "id": "M", "name": "M", "position": [50.0, 0.0, 0.0], "yaw": -45.0, "kind": "mirror", "diameter_mm": 25.0, "thickness_mm": 6.0, "substrate": "N-BK7", "radius_mm": 1e30,
            "coating": {"type": "stack", "formula": f, "design_nm": 1064.0, "high": "TiO2 (film)", "low": "SiO2 (film)"} });
        expect_err(json!([laser(), m]), json!({}), "more than 10000 layers");
    }
}

#[test]
fn edge_cases_give_clean_results() {
    assert_clean(&run(json!([]), json!({})).unwrap());
    assert_clean(&run(json!([laser(), det()]), json!({ "rays_per_source": 0 })).unwrap());
    let mut l = laser();
    l["power_w"] = json!(0.0);
    assert_clean(&run(json!([l, det()]), json!({})).unwrap());
    // a tiny (stiff) beam dump: quasi-steady thermal model instead of millions of RK4 steps
    let t0 = std::time::Instant::now();
    let r = run(json!([laser(), json!({ "id": "B", "name": "B", "position": [50.0, 0.0, 0.0], "kind": "beam_dump", "width_mm": 0.01, "height_mm": 0.01, "depth_mm": 0.01, "thermal_material": "Copper" })]), json!({})).unwrap();
    assert_clean(&r);
    assert!(t0.elapsed().as_secs_f64() < 10.0, "thermal transient took {:?}", t0.elapsed());
    let th = &r.thermal[0];
    assert!((th.end_temp_c - th.steady_state_c).abs() < 1e-6 * th.steady_state_c.abs().max(1.0));
}

#[test]
fn no_power_threshold_cannot_outlive_the_time_limit() {
    // Two facing uncoated windows with min_relative_power = 0 build an unbounded ray tree;
    // cancellation must reach inside a single ray's tree.
    let w = |id: &str, x: f64| json!({ "id": id, "name": id, "position": [x, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4, "center_thickness_mm": 3.0, "material": "N-BK7", "r1_mm": 1e30, "r2_mm": 1e30 });
    let s: Scene = serde_json::from_value(json!({ "ambient": "Air", "elements": [laser(), w("A", 50.0), w("B", 60.0)],
        "settings": { "rays_per_source": 10, "min_relative_power": 0.0, "max_depth": 4000, "wave": { "enabled": false } } })).unwrap();
    let t0 = std::time::Instant::now();
    let r = engine::simulate_cancellable(&s, &|| t0.elapsed().as_secs_f64() > 1.0);
    assert!(t0.elapsed().as_secs_f64() < 5.0, "cancellation took {:?}", t0.elapsed());
    assert!(r.is_err() || r.is_ok());
}

#[test]
fn fuzz_findings_stay_fixed() {
    // NaN wavelength / sizes that used to panic in sorts, a tube needing 1e17 rings, a coating
    // with an absurd design wavelength, a wavelength where the glass formula breaks down.
    let mut l = laser();
    l["spectrum"] = json!({ "kind": "gaussian", "center_nm": 1e-300, "fwhm_nm": 1.0 });
    let g = json!({ "id": "G", "name": "G", "position": [50.0, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4, "center_thickness_mm": 4.0, "material": "N-BK7", "r1_mm": 50.0, "r2_mm": -50.0 });
    expect_err(json!([l, g, det()]), json!({}), "1 nm – 1 mm"); // used to panic on a NaN in a sort
    expect_err(json!([laser(), json!({ "id": "G", "name": "G", "position": [50.0, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4, "center_thickness_mm": 1e300, "material": "N-BK7", "r1_mm": 50.0, "r2_mm": -50.0 })]), json!({}), "≤ 1e7 mm");
    expect_err(json!([laser(), json!({ "id": "T", "name": "T", "position": [20.0, 0.0, 0.0], "kind": "beam_tube", "inner_diameter_mm": 25.0, "wall_mm": 2.0,
        "segments": [{"type": "straight", "length_mm": 50.0}, {"type": "bend", "radius_mm": 1e30, "angle_deg": 90.0}] })]), json!({}), "triangles");
    let m = json!({ "id": "M", "name": "M", "position": [50.0, 0.0, 0.0], "yaw": -45.0, "kind": "mirror", "diameter_mm": 25.0, "thickness_mm": 6.0, "substrate": "N-BK7", "radius_mm": 1e30,
        "coating": {"type": "stack", "formula": "(HL)^8 H", "design_nm": 1e300, "high": "TiO2 (film)", "low": "SiO2 (film)"} });
    expect_err(json!([laser(), m]), json!({}), "design wavelength");
    let mut l = laser();
    l["spectrum"] = json!({ "kind": "monochromatic", "wl_nm": 90.0 });
    // N-SF6's Sellmeier gives n² < 0 at 90 nm (rays used to vanish from the power budget)
    expect_err(json!([l, json!({ "id": "G", "name": "G", "position": [50.0, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4, "center_thickness_mm": 4.0, "material": "N-SF6", "r1_mm": 50.0, "r2_mm": -50.0 })]), json!({}), "no valid refractive index");
    let mut g = json!({ "id": "G", "name": "G", "position": [50.0, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4, "center_thickness_mm": 4.0, "material": "N-BK7", "r1_mm": 50.0, "r2_mm": -50.0 });
    g["lidt"] = json!({ "pulsed": { "fluence_j_cm2": 5.0, "pulse_s": -1e-9, "wl_nm": 1064.0 } });
    expect_err(json!([laser(), g]), json!({}), "LIDT pulse length");
    expect_err(json!([laser(), json!({ "id": "M", "name": "M", "position": [50.0, 0.0, 0.0], "yaw": -45.0, "kind": "mirror", "diameter_mm": 25.0, "thickness_mm": 6.0, "substrate": "N-BK7",
        "radius_mm": -200.0, "decenter_mm": [1e300, 0.0], "coating": {"type": "ideal", "reflectance": 1.0} })]), json!({}), "decentre");
    // 1 TW into a dump: the transient must stay finite (explicit steps limited)
    let mut l = laser();
    l["power_w"] = json!(1e12);
    let r = run(json!([l, json!({ "id": "B", "name": "B", "position": [50.0, 0.0, 0.0], "kind": "beam_dump", "width_mm": 40.0, "height_mm": 40.0, "depth_mm": 20.0, "thermal_material": "Copper" })]), json!({})).unwrap();
    assert_clean(&r);
}
