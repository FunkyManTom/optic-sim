//! Damage, B-integral and thermal-lensing checks against hand calculations.

use engine::scene::Scene;
use serde_json::{Value, json};
use std::f64::consts::PI;

fn approx(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: got {a}, expected {b} ± {tol}");
}

fn laser(power: f64, w0: f64, emission: Value) -> Value {
    json!({ "id": "L", "name": "L", "position": [0.0, 0.0, 0.0], "kind": "laser_source", "power_w": power,
            "spectrum": { "kind": "monochromatic", "wl_nm": 1064.0 }, "waist_mm": [w0, w0], "waist_z_mm": [0.0, 0.0],
            "m2": [1.0, 1.0], "polarization": {"type": "linear", "angle_deg": 0.0}, "emission": emission })
}

fn window(x: f64, t: f64, coat: Value, lidt: Value) -> Value {
    json!({ "id": "W", "name": "W", "position": [x, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4, "center_thickness_mm": t,
            "material": "Fused Silica", "r1_mm": 1e30, "r2_mm": 1e30, "coating1": coat, "coating2": {"type": "ideal", "reflectance": 0.0},
            "lidt": lidt })
}

fn sim(els: Value) -> engine::SimResult {
    let s: Scene = serde_json::from_value(json!({ "ambient": "Vacuum", "elements": els, "settings": { "rays_per_source": 4000, "wave": {"enabled": false} } })).unwrap();
    engine::simulate(&s).unwrap()
}

#[test]
fn pulsed_and_cw_damage_with_scaling() {
    // 0.1 W at 10 Hz, 10 ns → 10 mJ; w = 1 mm → peak fluence 2E/(πw²) = 0.6366 J/cm²
    let lidt = json!({ "pulsed": { "fluence_j_cm2": 5.0, "pulse_s": 20e-9, "wl_nm": 532.0 }, "cw": { "w_per_cm": 2.0, "wl_nm": 1064.0 } });
    let r = sim(json!([laser(0.1, 1.0, json!({"type": "pulsed", "duration_s": 1e-8, "rep_rate_hz": 10.0})),
        window(10.0, 3.0, json!({"type": "ideal", "reflectance": 0.0}), lidt)]));
    let p = r.safety.damage.iter().find(|d| d.kind == "pulsed fluence" && d.surface.ends_with("surface 1")).unwrap();
    // beam 10 mm from its waist: w ≈ 1 mm (z_R ≈ 2.95 m)
    let w = (1.0f64 + (8.5f64 / (PI * 1.0 / 1.064e-3)).powi(2)).sqrt();
    approx(p.value, 2.0 * 0.01 / (PI * w * w) * 100.0, 1e-4, "peak fluence");
    // threshold scaled: 5 J/cm² · √(10/20) · (1064/532)
    approx(p.threshold, 5.0 * (0.5f64).sqrt() * 2.0, 1e-9, "scaled pulsed LIDT");
    let c = r.safety.damage.iter().find(|d| d.kind == "CW linear power density" && d.surface.ends_with("surface 1")).unwrap();
    approx(c.value, 0.1 / (2.0 * w) * 10.0, 1e-5, "linear power density (W/cm)");
    assert_eq!(c.level, "ok");
    // 1 J pulses → damage likely
    let r = sim(json!([laser(10.0, 1.0, json!({"type": "pulsed", "duration_s": 1e-8, "rep_rate_hz": 10.0})),
        window(10.0, 3.0, json!({"type": "ideal", "reflectance": 0.0}), json!({ "pulsed": { "fluence_j_cm2": 5.0, "pulse_s": 1e-8, "wl_nm": 1064.0 } }))]));
    assert!(r.safety.damage.iter().any(|d| d.level == "damage likely"));
    assert!(r.warnings.iter().any(|w| w.contains("damage likely")));
}

#[test]
fn b_integral_through_a_thick_window() {
    // 1 MW peak, w = 2 mm collimated (z_R ≫ glass), 20 mm fused silica, vacuum around it
    let p_avg = 1.0;
    let (tau, rr) = (1e-8, 1e2);
    let p_peak = 2.0 * (2f64.ln() / PI).sqrt() * p_avg / rr / tau;
    let r = sim(json!([laser(p_avg, 2.0, json!({"type": "pulsed", "duration_s": tau, "rep_rate_hz": rr})),
        window(50.0, 20.0, json!({"type": "ideal", "reflectance": 0.0}), Value::Null)]));
    let b = &r.safety.b_integral[0];
    let i_peak = 2.0 * p_peak / (PI * (2e-3f64).powi(2)); // W/m²
    let expected = 2.0 * PI / 1.064e-6 * 2.74e-20 * i_peak * 0.020;
    approx(b.total_rad, expected, 0.01 * expected, "B-integral");
    assert_eq!(b.contributions[0].0, "W");
}

#[test]
fn thermal_lens_from_absorbed_power() {
    // 100 W CW, 1 % absorbed in a coating of a fused-silica window, w = 2 mm
    let r = sim(json!([laser(100.0, 2.0, json!({"type": "cw"})),
        window(10.0, 3.0, json!({"type": "ideal", "reflectance": 0.0, "absorptance": 0.01}), Value::Null)]));
    let t = r.safety.thermal_lens.iter().find(|t| t.element_id == "W").unwrap();
    approx(t.heat_w, 1.0, 1e-6, "absorbed power");
    let (k, dndt) = (1.38, 1.0e-5);
    let w = t.beam_radius_mm * 1e-3;
    approx(t.focal_length_mm, PI * k * w * w / (1.0 * dndt) * 1e3, 1e-6, "thermal focal length (mm)");
    approx(t.opd_waves, 1.0 * dndt / (2.0 * PI * k) / 1.064e-6, 1e-9, "OPD in waves");
}

#[test]
fn thermal_lens_heat_in_monte_carlo_mode() {
    // Regression: coating absorption must be booked as heat in Monte-Carlo mode too.
    // 100 W, 1 % coating absorptance → 1 W heat (MC estimate, ±5σ of a binomial with 20k rays).
    let els = json!([laser(100.0, 2.0, json!({"type": "cw"})),
        window(10.0, 3.0, json!({"type": "ideal", "reflectance": 0.0, "absorptance": 0.01}), Value::Null)]);
    let s: Scene = serde_json::from_value(json!({ "ambient": "Vacuum", "elements": els,
        "settings": { "rays_per_source": 20000, "mode": "monte_carlo", "wave": {"enabled": false} } })).unwrap();
    let r = engine::simulate(&s).unwrap();
    let t = r.safety.thermal_lens.iter().find(|t| t.element_id == "W").expect("thermal lens reported in MC mode");
    let sigma = 100.0 * (0.01f64 * 0.99 / 20000.0).sqrt();
    approx(t.heat_w, 1.0, 5.0 * sigma, "MC absorbed heat");
}

#[test]
fn thermal_lens_uses_wavelength_of_its_beam() {
    // Regression: two lasers; only the 532 nm one passes the absorbing window. The OPD in
    // waves must use 532 nm, not the first source's wavelength.
    let mut ir = laser(1.0, 1.0, json!({"type": "cw"}));
    ir["id"] = json!("IR");
    ir["position"] = json!([0.0, 100.0, 0.0]);
    let mut green = laser(100.0, 2.0, json!({"type": "cw"}));
    green["id"] = json!("G");
    green["spectrum"] = json!({ "kind": "monochromatic", "wl_nm": 532.0 });
    let r = sim(json!([ir, green, window(10.0, 3.0, json!({"type": "ideal", "reflectance": 0.0, "absorptance": 0.01}), Value::Null)]));
    let t = r.safety.thermal_lens.iter().find(|t| t.element_id == "W").unwrap();
    let (k, dndt) = (1.38, 1.0e-5);
    approx(t.opd_waves, t.heat_w * dndt / (2.0 * PI * k) / 0.532e-6, 1e-9, "OPD in waves at 532 nm");
}
