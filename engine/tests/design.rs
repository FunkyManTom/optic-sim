use engine::design::{self, OptimizeRequest, ToleranceRequest};
use serde_json::{Value, json};

fn expander() -> Value {
    let s: Value = serde_json::from_str(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/beam_expander_example.json")).unwrap()).unwrap();
    s
}

#[test]
fn path_resolution() {
    let s = expander();
    assert_eq!(design::resolve_path(&s, "/elements/@l2/position/0").unwrap(), "/elements/2/position/0");
    assert_eq!(design::get_value(&s, "/elements/@l2/position/0").unwrap(), 110.0);
    assert!(design::get_value(&s, "/elements/@nope/position/0").is_err());
}

#[test]
fn optimise_galilean_expander_collimation() {
    let mut s = expander();
    s["elements"][2]["position"][0] = json!(125.0); // detuned start
    let req: OptimizeRequest = serde_json::from_value(json!({
        "scene": s,
        "variables": [{"path": "/elements/@l2/position/0", "min": 90.0, "max": 130.0}],
        "goals": [{"quantity": "divergence", "element": "l2", "mode": "minimize"}],
        "rays": 2000,
        "max_evaluations": 80
    }))
    .unwrap();
    let r = design::optimize(&req, &|| false).unwrap();
    let x = r.variables[0].2;
    let div = r.best.goals[0].value; // mrad
    assert!(div < 0.5 * r.start.goals[0].value, "divergence {div} vs start {}", r.start.goals[0].value);
    // the optimum is the beam's minimum divergence: the waist then sits near the lens and the
    // beam obeys the M² invariant θ·w₀ = M² λ / π (M² = 1.2, λ = 1.064 µm)
    let w0 = {
        let rq: OptimizeRequest = serde_json::from_value(json!({
            "scene": r.scene, "variables": [{"path": "/elements/@l2/position/0", "min": 90.0, "max": 130.0}],
            "goals": [{"quantity": "waist_radius", "element": "l2"}], "rays": 2000, "max_evaluations": 1
        }))
        .unwrap();
        design::optimize(&rq, &|| false).unwrap().start.goals[0].value
    };
    let inv = div * 1e-3 * w0 * std::f64::consts::PI / 1.064e-3;
    assert!((inv - 1.2).abs() < 0.03, "θ·w0·π/λ = {inv} (x = {x}, θ = {div} mrad, w0 = {w0} mm)");
    assert!(x > 95.0 && x < 115.0, "L2 at {x}");
    assert!(r.history.windows(2).all(|w| w[1] <= w[0] + 1e-12), "best merit never increases");
}

#[test]
fn tolerance_expander() {
    let s = expander();
    let req: ToleranceRequest = serde_json::from_value(json!({
        "scene": s,
        "tolerances": [
            {"path": "/elements/@l2/position/0", "delta": 1.0},
            {"path": "/elements/@l1/position/1", "delta": 0.2, "distribution": "normal"}
        ],
        "goals": [
            {"quantity": "beam_radius", "element": "l2", "mode": "at_most", "value": 10.0},
            {"quantity": "detector_fraction", "detector": "probe", "mode": "at_least", "value": 0.5}
        ],
        "trials": 12,
        "rays": 1000
    }))
    .unwrap();
    let r = design::tolerance(&req, &|| false).unwrap();
    assert_eq!(r.trials.len(), 12);
    assert_eq!(r.sensitivities.len(), 2);
    assert_eq!(r.stats.len(), 2);
    assert!(r.yield_fraction > 0.99, "loose limits → every trial passes: {}", r.yield_fraction);
    for st in &r.stats {
        assert!(st.p5 <= st.p50 && st.p50 <= st.p95, "{st:?}");
    }
}
