//! Beam tubes: clear passage, wall strikes in a bend, and wall irradiance.

use engine::math::Vec3;
use engine::scene::{Scene, TubeSegment};
use engine::tube;
use serde_json::{Value, json};

fn approx(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: got {a}, expected {b} ± {tol}");
}

fn sim(segments: Value, w0: f64, rays: usize) -> engine::SimResult {
    sim_with(segments, w0, rays, vec![json!({ "id": "D", "name": "D", "position": [400.0, 0.0, 0.0], "kind": "detector", "width_mm": 40.0, "height_mm": 40.0, "nx": 64, "ny": 64 })])
}

fn sim_with(segments: Value, w0: f64, rays: usize, extra: Vec<Value>) -> engine::SimResult {
    let mut els = vec![
        json!({ "id": "L", "name": "L", "position": [0.0, 0.0, 0.0], "kind": "laser_source", "power_w": 1.0,
          "spectrum": { "kind": "monochromatic", "wl_nm": 1064.0 }, "waist_mm": [w0, w0], "waist_z_mm": [0.0, 0.0],
          "m2": [1.0, 1.0], "polarization": {"type": "linear", "angle_deg": 0.0} }),
        json!({ "id": "T", "name": "Tube", "position": [20.0, 0.0, 0.0], "kind": "beam_tube", "inner_diameter_mm": 25.0, "wall_mm": 2.0, "segments": segments }),
    ];
    els.extend(extra);
    let s: Scene = serde_json::from_value(json!({ "ambient": "Vacuum", "elements": els, "settings": { "rays_per_source": rays, "wave": {"enabled": false} } })).unwrap();
    engine::simulate(&s).unwrap()
}

#[test]
fn straight_tube_passes_the_beam() {
    let r = sim(json!([{"type": "straight", "length_mm": 300.0}]), 2.0, 20000);
    approx(r.detectors[0].fraction, 1.0, 1e-9, "transmitted");
    assert_eq!(r.tubes[0].absorbed_w, 0.0);
    assert!(r.tubes[0].strike_mm.is_none());
    assert!(!r.warnings.iter().any(|w| w.contains("tube wall")), "{:?}", r.warnings);
}

#[test]
fn bend_geometry_is_exact() {
    // 90° bend of radius 100 toward +x after 50 mm, then 30 mm straight: end at (100, 0, 150) heading +x
    let segs = vec![
        TubeSegment::Straight { length_mm: 50.0 },
        TubeSegment::Bend { radius_mm: 100.0, angle_deg: 90.0, toward_deg: 0.0 },
        TubeSegment::Straight { length_mm: 30.0 },
    ];
    let st = tube::stations(&segs, 14.5, 0.002);
    let end = st.last().unwrap();
    assert!((end.c - Vec3::new(130.0, 0.0, 150.0)).norm() < 1e-9, "{:?}", end.c);
    assert!((end.t - Vec3::new(1.0, 0.0, 0.0)).norm() < 1e-12);
    approx(end.s, 80.0 + 50.0 * std::f64::consts::PI, 1e-9, "arc length");
    // bending "up" (toward local +y) keeps the path in the y–z plane
    let up = tube::stations(&[TubeSegment::Bend { radius_mm: 50.0, angle_deg: 90.0, toward_deg: 90.0 }], 14.5, 0.002);
    assert!((up.last().unwrap().c - Vec3::new(0.0, 50.0, 50.0)).norm() < 1e-9);
    // every inner-wall vertex lies on the torus / cylinder within the tolerance
    let tris = tube::triangles(25.0, 2.0, &segs, 0.002);
    for t in tris.iter().step_by(97) {
        for p in t {
            let (_, _, r, _) = tube::locate(&tube::pieces(&segs), *p);
            assert!((r - 12.5).abs() < 1e-6 || (r - 14.5).abs() < 1e-6 || (r > 12.5 && r < 14.5), "vertex off the wall: r = {r}");
        }
    }
    assert!(tube::validate(25.0, 2.0, &[TubeSegment::Bend { radius_mm: 10.0, angle_deg: 90.0, toward_deg: 0.0 }]).is_err());
}

#[test]
fn beam_runs_into_the_bend() {
    // collimated beam (w = 3 mm, z_R ≈ 27 m) continues straight into the outer wall of the bend
    let (l0, rb, ri): (f64, f64, f64) = (100.0, 100.0, 12.5);
    let r = sim(json!([{"type": "straight", "length_mm": l0}, {"type": "bend", "radius_mm": rb, "angle_deg": 90.0}, {"type": "straight", "length_mm": 50.0}]), 3.0, 200_000);
    let t = &r.tubes[0];
    approx(t.absorbed_fraction, 1.0, 1e-9, "everything ends on the wall");
    approx(r.detectors[0].power_w, 0.0, 0.0, "nothing reaches the detector");
    // beam axis x = 0 meets the outer wall (x − R)² + (z − l0)² = (R + ri)² at z − l0 = √((R+ri)² − R²)
    let dz = ((rb + ri) * (rb + ri) - rb * rb).sqrt();
    let ang = (dz / rb).atan();
    let s_hit = l0 + rb * ang;
    approx(t.peak_at_mm, s_hit, 1.0, "strike position along the tube");
    let [s0, s1] = t.strike_mm.unwrap();
    assert!(s0 < s_hit && s_hit < s1, "strike range {s0}–{s1} contains {s_hit}");
    // peak irradiance on the wall = I₀ cos(incidence); I₀ = 2P/(πw²)
    let cos_inc = dz / (rb + ri);
    let expect = 2.0 / (std::f64::consts::PI * 9.0) * cos_inc * 100.0;
    approx(t.peak_irradiance_w_cm2, expect, 0.05 * expect, "peak wall irradiance (W/cm²)");
    let total: f64 = t.profile_w_per_mm.iter().sum::<f64>() * t.bin_mm;
    approx(total, t.absorbed_w, 1e-9, "profile integrates to the absorbed power");
    assert!(r.warnings.iter().any(|w| w.contains("tube wall")), "{:?}", r.warnings);
}

#[test]
fn mitred_elbow_with_fold_mirror() {
    // tube along world +X from x = 20, 90° mitred corner at x = 120 turning toward world +Y
    let segs = json!([{"type": "straight", "length_mm": 100.0}, {"type": "bend", "radius_mm": 0.0, "angle_deg": 90.0, "toward_deg": 0.0}, {"type": "straight", "length_mm": 150.0}]);
    let mirror = json!({ "id": "M", "name": "M", "position": [120.0, 0.0, 0.0], "yaw": -45.0, "kind": "mirror", "diameter_mm": 20.0, "thickness_mm": 3.0,
        "substrate": "Fused Silica", "radius_mm": 1e30, "conic": 0.0, "coating": {"type": "ideal", "reflectance": 1.0} });
    let det = json!({ "id": "D", "name": "D", "position": [120.0, 300.0, 0.0], "yaw": 90.0, "kind": "detector", "width_mm": 40.0, "height_mm": 40.0, "nx": 64, "ny": 64 });
    let r = sim_with(segs.clone(), 3.0, 20000, vec![mirror, det.clone()]);
    approx(r.detectors[0].fraction, 1.0, 1e-9, "folded beam leaves through the second leg");
    assert_eq!(r.tubes[0].absorbed_w, 0.0);
    approx(r.tubes[0].length_mm, 250.0, 1e-12, "a mitre adds no length");
    // without the mirror the beam runs into the far wall of the second leg, square on
    let r = sim_with(segs, 3.0, 200_000, vec![det]);
    let t = &r.tubes[0];
    approx(t.absorbed_fraction, 1.0, 1e-9, "absorbed by the elbow");
    approx(t.peak_at_mm, 100.0, 1.0, "strike at the corner");
    let i0 = 2.0 / (std::f64::consts::PI * 9.0) * 100.0;
    approx(t.peak_irradiance_w_cm2, i0, 0.05 * i0, "normal-incidence peak irradiance");
    // a mitre needs straight tube either side, long enough for the oblique joint
    let bad = [TubeSegment::Straight { length_mm: 10.0 }, TubeSegment::Bend { radius_mm: 0.0, angle_deg: 90.0, toward_deg: 0.0 }, TubeSegment::Straight { length_mm: 100.0 }];
    assert!(tube::validate(25.0, 2.0, &bad).is_err());
}

#[test]
fn mitre_mesh_is_watertight() {
    // every edge of a closed triangle mesh is shared by exactly two triangles
    for toward in [0.0, 37.0, 90.0] {
        let segs = [
            TubeSegment::Straight { length_mm: 60.0 },
            TubeSegment::Bend { radius_mm: 0.0, angle_deg: 70.0, toward_deg: toward },
            TubeSegment::Straight { length_mm: 60.0 },
            TubeSegment::Bend { radius_mm: 40.0, angle_deg: 45.0, toward_deg: 90.0 },
            TubeSegment::Straight { length_mm: 30.0 },
        ];
        let tris = tube::triangles(20.0, 2.0, &segs, 0.01);
        let key = |p: Vec3| ((p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64, (p.z * 1e6).round() as i64);
        let mut edges = std::collections::HashMap::new();
        for t in &tris {
            for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                let (ka, kb) = (key(a), key(b));
                *edges.entry(if ka < kb { (ka, kb) } else { (kb, ka) }).or_insert(0) += 1;
            }
        }
        let open = edges.values().filter(|&&n| n != 2).count();
        assert_eq!(open, 0, "toward {toward}: {open} unmatched edges");
    }
}
