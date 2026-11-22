//! Scene benchmark: `cargo run --release --example bench -- scene.json [rays] [repeats] [threads]`
//! Prints per-phase wall time, power accounting and warnings.
use engine::Scene;
use std::time::Instant;

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let mut scene: Scene = serde_json::from_str(&std::fs::read_to_string(&a[1]).unwrap()).unwrap();
    if let Some(r) = a.get(2).and_then(|v| v.parse().ok()) {
        scene.settings.rays_per_source = r;
    }
    let reps: usize = a.get(3).and_then(|v| v.parse().ok()).unwrap_or(1);
    if let Some(t) = a.get(4).and_then(|v| v.parse::<usize>().ok()) {
        rayon::ThreadPoolBuilder::new().num_threads(t).build_global().unwrap();
    }
    for i in 0..reps {
        let t = Instant::now();
        let r = engine::simulate(&scene).unwrap();
        let total = t.elapsed().as_secs_f64() * 1e3;
        let json = serde_json::to_string(&r).unwrap();
        let ser = t.elapsed().as_secs_f64() * 1e3 - total;
        println!("run {i}: total {total:.0} ms (+ serialise {ser:.0} ms, {:.1} MB) · {} rays · {} segments · {} threads", json.len() as f64 / 1e6, r.stats.rays_traced, r.stats.segments_traced, r.stats.threads);
        println!("  phases: {}", r.stats.phases_ms.iter().map(|(n, t)| format!("{n} {t:.0}")).collect::<Vec<_>>().join(" · "));
        if i == 0 {
            let ac = &r.accounting;
            println!("  launched {:.4} W · absorbed {:.4} · detected {:.4} · escaped {:.4} · threshold {:.2e} · depth {:.2e} · unaccounted {:.2e} · mismatches {}", ac.launched_w, ac.absorbed_w, ac.detected_w, ac.escaped_w, ac.below_threshold_w, ac.max_depth_w, ac.unaccounted_w, r.stats.medium_mismatches);
            for d in &r.detectors {
                println!("  det {:<28} {:.4e} W ({:.3} %)", d.name, d.power_w, 100.0 * d.fraction);
            }
            for e in &r.elements {
                println!("  abs {:<28} {:.4e} W", e.name, e.absorbed_w);
            }
            println!("  wave paths {} · conversions {}", r.wave.paths.len(), r.conversions.len());
            for w in &r.warnings {
                println!("  ⚠ {w}");
            }
        }
    }
}
