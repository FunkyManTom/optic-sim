//! Double refraction and frequency conversion inside full simulations.

use engine::material::find;
use engine::math::Vec3;
use engine::nlo::{Pol, kz_mode};
use engine::scene::Scene;
use serde_json::{Value, json};

fn approx(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: got {a}, expected {b} ± {tol}");
}

fn laser(wl: f64, w0: f64, pol_deg: f64, power: f64, emission: Value) -> Value {
    json!({ "id": "L", "name": "L", "position": [0.0, 0.0, 0.0], "kind": "laser_source", "power_w": power,
            "spectrum": { "kind": "monochromatic", "wl_nm": wl }, "waist_mm": [w0, w0], "waist_z_mm": [0.0, 0.0],
            "m2": [1.0, 1.0], "polarization": {"type": "linear", "angle_deg": pol_deg}, "emission": emission })
}

fn det(id: &str, x: f64, size: f64) -> Value {
    json!({ "id": id, "name": id, "position": [x, 0.0, 0.0], "kind": "detector", "width_mm": size, "height_mm": size, "nx": 128, "ny": 128 })
}

fn sim(els: Value, rays: usize) -> engine::SimResult {
    let s: Scene = serde_json::from_value(json!({ "ambient": "Vacuum", "elements": els, "settings": { "rays_per_source": rays, "wave": {"enabled": false} } })).unwrap();
    engine::simulate(&s).unwrap()
}

#[test]
fn calcite_beam_displacer_walk_off() {
    let calcite = find("Calcite").unwrap();
    let (no, ne) = (calcite.index(0.6328).re, calcite.index_e(0.6328).unwrap().re);
    let l = 10.0;
    let sep = l * (no * no - ne * ne) / (no * no + ne * ne);
    let disp = json!({ "id": "BD", "name": "BD", "position": [50.0, 0.0, 0.0], "kind": "beam_displacer", "width_mm": 10.0, "height_mm": 10.0,
        "length_mm": l, "material": "Calcite", "axis_deg": 45.0, "coating": {"type": "ideal", "reflectance": 0.0} });
    // horizontal polarisation (local x, in the plane of the optic axis) = extraordinary
    let r = sim(json!([laser(632.8, 0.2, 0.0, 1.0, json!({"type": "cw"})), disp.clone(), det("D", 150.0, 6.0)]), 4000);
    approx(r.detectors[0].centroid_mm[0].abs(), sep, 0.01 * sep, "e-ray lateral displacement");
    approx(r.detectors[0].fraction, 1.0, 1e-6, "all power transmitted");
    // vertical polarisation = ordinary: no displacement
    let r = sim(json!([laser(632.8, 0.2, 90.0, 1.0, json!({"type": "cw"})), disp, det("D", 150.0, 6.0)]), 4000);
    approx(r.detectors[0].centroid_mm[0], 0.0, 6e-3, "o-ray undisplaced (MC noise σ≈1.6 µm)");
    // the displaced beam leaves parallel: same displacement at another distance
    let r2 = sim(json!([laser(632.8, 0.2, 0.0, 1.0, json!({"type": "cw"})), json!({ "id": "BD", "name": "BD", "position": [50.0, 0.0, 0.0], "kind": "beam_displacer",
        "width_mm": 10.0, "height_mm": 10.0, "length_mm": l, "material": "Calcite", "axis_deg": 45.0, "coating": {"type": "ideal", "reflectance": 0.0} }), det("D", 300.0, 6.0)]), 4000);
    approx(r2.detectors[0].centroid_mm[0].abs(), sep, 0.01 * sep, "exits parallel");
}

fn axis(t: f64) -> Vec3 {
    Vec3::new(t.sin(), 0.0, t.cos())
}

fn bisect(f: impl Fn(f64) -> f64) -> f64 {
    let (mut lo, mut hi) = (0.05, 1.5);
    for _ in 0..100 {
        let m = 0.5 * (lo + hi);
        if f(lo) * f(m) <= 0.0 { hi = m } else { lo = m }
    }
    0.5 * (lo + hi)
}

fn crystal(id: &str, x: f64, l: f64, theta: f64, azimuth: f64, phi: f64, process: &str) -> Value {
    json!({ "id": id, "name": id, "position": [x, 0.0, 0.0], "kind": "nonlinear_crystal", "width_mm": 8.0, "height_mm": 8.0,
        "length_mm": l, "material": "BBO", "theta_deg": theta, "axis_azimuth_deg": azimuth, "phi_deg": phi, "process": process,
        "coating": {"type": "ideal", "reflectance": 0.0}, "grid": 64 })
}

#[test]
fn shg_and_third_harmonic_cascade() {
    let bbo = find("BBO").unwrap();
    let th_shg = bisect(|t| 2.0 * kz_mode(&bbo, Pol::O, 1.064, axis(t), 0.0, 0.0).unwrap() - kz_mode(&bbo, Pol::E, 0.532, axis(t), 0.0, 0.0).unwrap());
    let l3 = 1.0 / (1.0 / 1.064 + 1.0 / 0.532);
    // type II: e(1064) + o(532) → e(355)
    let th_thg = bisect(|t| kz_mode(&bbo, Pol::E, 1.064, axis(t), 0.0, 0.0).unwrap() + kz_mode(&bbo, Pol::O, 0.532, axis(t), 0.0, 0.0).unwrap() - kz_mode(&bbo, Pol::E, l3, axis(t), 0.0, 0.0).unwrap());
    approx(th_thg.to_degrees(), 38.6, 0.3, "BBO type II THG phase-matching angle");
    // 10 mJ, 10 ns at 10 Hz, vertical polarisation (= o for an optic axis in the horizontal plane)
    let pulsed = json!({"type": "pulsed", "duration_s": 1e-8, "rep_rate_hz": 10.0});
    let r = sim(json!([laser(1064.0, 1.5, 90.0, 0.1, pulsed), crystal("SHG", 50.0, 4.0, th_shg.to_degrees(), 0.0, 90.0, "shg_i"),
        // optic axis in the vertical plane: 1064 (vertical) is e, the horizontal SHG is o
        crystal("THG", 80.0, 4.0, th_thg.to_degrees(), 90.0, 0.0, "sfg_ii"), det("D", 150.0, 12.0)]), 20000);
    assert_eq!(r.conversions.len(), 2, "{:?}", r.warnings);
    let shg = &r.conversions[0];
    approx(shg.output_wavelength_nm, 532.0, 1e-6, "SHG wavelength");
    // small-signal estimate: η ≈ C·P/(π w²) (Gaussian beam) ÷ √2 (Gaussian pulse) ≈ 3.6 %
    assert!(shg.efficiency > 0.025 && shg.efficiency < 0.05, "SHG efficiency {}", shg.efficiency);
    approx(shg.delta_k_l_rad, 0.0, 1e-3, "SHG phase matched");
    let thg = &r.conversions[1];
    approx(thg.output_wavelength_nm, l3 * 1e3, 1e-6, "THG wavelength");
    // type II (eoe) in 3m: d_eff = d22 cos²θ cos3φ = 2.2·cos²(38.6°) ≈ 1.34 pm/V at φ = 0
    approx(thg.d_eff_pm_v, 2.2 * th_thg.cos().powi(2), 1e-6, "THG d_eff");
    // small-signal SFG ∝ P(532) · P(1064): well below the SHG, but clearly non-zero
    assert!(thg.efficiency > 1e-4 && thg.efficiency < shg.efficiency, "THG efficiency {}", thg.efficiency);
    // three beams reach the detector; energy is accounted for
    assert_eq!(r.sources.len(), 3);
    assert!(r.sources[1].generated_by.is_some() && r.sources[2].generated_by.is_some());
    let a = &r.accounting;
    assert!(a.unaccounted_w.abs() < 1e-9 * a.launched_w, "unaccounted {}", a.unaccounted_w);
    // depletion applied to rays matches the generated power (Manley–Rowe, few % sampling noise)
    approx(a.converted_w, a.generated_w, 0.05 * a.generated_w, "converted vs generated power");
    let d = &r.detectors[0];
    assert!(d.power_by_source.iter().all(|p| *p > 0.0), "all three wavelengths on the detector: {:?}", d.power_by_source);
}
