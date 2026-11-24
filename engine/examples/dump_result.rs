//! Result fingerprint for regression checks:
//! `cargo run --release --example dump_result -- scene.json out.json [threads]`
//! Writes the full SimResult as JSON without the timing statistics, so two builds can be
//! compared number by number (the trace sums in a scheduling-dependent order, so expect
//! round-off-level differences of ~1e-16 relative; use 1 thread for bit-identical runs).
use engine::Scene;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let scene: Scene = serde_json::from_str(&std::fs::read_to_string(&a[1]).unwrap()).unwrap();
    if let Some(t) = a.get(3).and_then(|v| v.parse::<usize>().ok()) {
        rayon::ThreadPoolBuilder::new().num_threads(t).build_global().unwrap();
    }
    let r = engine::simulate(&scene).unwrap();
    let mut v = serde_json::to_value(&r).unwrap();
    v.as_object_mut().unwrap().remove("stats");
    v["wave"].as_object_mut().map(|w| w.remove("elapsed_ms"));
    std::fs::write(&a[2], serde_json::to_string(&v).unwrap()).unwrap();
}
