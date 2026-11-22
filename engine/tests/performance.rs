//! Speed options must not change the physics: Russian roulette stays unbiased and keeps the
//! energy balance closed; switching wave optics off for a detector only drops its paths.

use engine::scene::Scene;
use serde_json::{Value, json};

fn scene(roulette: f64, wave_on_cam: bool, extra: Vec<Value>) -> Scene {
    // HeNe through four uncoated windows: hundreds of weak multi-bounce ghosts
    let mut els = vec![json!({ "id": "L", "name": "L", "position": [0.0, 0.0, 0.0], "kind": "laser_source", "power_w": 1.0,
        "spectrum": { "kind": "monochromatic", "wl_nm": 632.8 }, "waist_mm": [1.0, 1.0], "waist_z_mm": [0.0, 0.0],
        "m2": [1.0, 1.0], "polarization": {"type": "linear", "angle_deg": 0.0} })];
    for (i, x) in [40.0, 60.0, 80.0, 100.0].iter().enumerate() {
        els.push(json!({ "id": format!("W{i}"), "name": format!("W{i}"), "position": [x, 0.0, 0.0], "yaw": 0.5 * i as f64, "kind": "lens", "diameter_mm": 25.4,
            "center_thickness_mm": 3.0, "material": "N-BK7", "r1_mm": 1e30, "r2_mm": 1e30, "coating1": {"type": "none"}, "coating2": {"type": "none"} }));
    }
    els.push(json!({ "id": "cam", "name": "cam", "position": [200.0, 0.0, 0.0], "kind": "detector", "width_mm": 10.0, "height_mm": 10.0, "nx": 32, "ny": 32, "wave": wave_on_cam }));
    els.push(json!({ "id": "back", "name": "back", "position": [-20.0, 0.0, 0.0], "yaw": 180.0, "kind": "detector", "width_mm": 30.0, "height_mm": 30.0, "nx": 16, "ny": 16, "wave": false }));
    els.extend(extra);
    serde_json::from_value(json!({ "ambient": "Air", "elements": els, "settings": { "rays_per_source": 20000, "roulette_relative_power": roulette,
        "wave": {"enabled": true, "grid": 64, "max_paths": 8} } })).unwrap()
}

#[test]
fn roulette_is_unbiased_and_cheaper() {
    let exact = engine::simulate(&scene(0.0, true, vec![])).unwrap();
    let rr = engine::simulate(&scene(1e-3, true, vec![])).unwrap();
    assert!(rr.stats.segments_traced * 2 < exact.stats.segments_traced, "{} vs {}", rr.stats.segments_traced, exact.stats.segments_traced);
    for (a, b) in exact.detectors.iter().zip(&rr.detectors) {
        // forward camera: ~0.7 W, back detector: ghost light only (~5 %)
        let tol = 0.01 * a.power_w.max(1e-3);
        assert!((a.power_w - b.power_w).abs() < tol, "{}: {} vs {}", a.id, a.power_w, b.power_w);
    }
    let ac = &rr.accounting;
    assert!(ac.unaccounted_w.abs() < 1e-9, "balance closes: {}", ac.unaccounted_w);
    assert!(ac.roulette_w.abs() < 2e-3, "roulette net ≈ 0: {}", ac.roulette_w);
}

#[test]
fn wave_optics_only_for_selected_detectors() {
    let on = engine::simulate(&scene(0.0, true, vec![])).unwrap();
    assert!(on.wave.paths.len() > 0);
    assert!(on.wave.detectors.iter().any(|d| d.id == "cam"));
    let off = engine::simulate(&scene(0.0, false, vec![])).unwrap();
    assert_eq!(off.wave.paths.len(), 0, "no detector wants coherent results");
    // the ray-traced results are untouched
    assert_eq!(on.detectors[0].power_w, off.detectors[0].power_w);
}
