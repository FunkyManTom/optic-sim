//! Imported Thorlabs parts (Zemax prescriptions) checked against their design data.

use engine::material::find;
use engine::scene::{ElementKind, Scene};
use serde_json::{Value, json};

fn part(file: &str, id: &str, x: f64) -> (Value, engine::import::ZmxImport) {
    let bytes = std::fs::read(format!("{}/tests/data/{file}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let imp = engine::import::parse_zmx(&engine::import::decode_text(&bytes), &[]).unwrap();
    let mut el = serde_json::to_value(&imp.kind).unwrap();
    el["id"] = json!(id);
    el["name"] = json!(id);
    el["position"] = json!([x, 0.0, 0.0]);
    (el, imp)
}

fn span(imp: &engine::import::ZmxImport) -> (f64, f64) {
    let ElementKind::Assembly { surfaces, .. } = &imp.kind else { panic!() };
    (surfaces.first().unwrap().z_mm, surfaces.last().unwrap().z_mm)
}

fn scene(els: Value, settings: Value) -> Scene {
    serde_json::from_value(json!({ "ambient": "Air", "elements": els, "settings": settings })).unwrap()
}

fn laser(wl: f64, w0: f64) -> Value {
    json!({ "id": "L", "name": "L", "position": [0.0, 0.0, 0.0], "kind": "laser_source", "power_w": 1.0,
            "spectrum": { "kind": "monochromatic", "wl_nm": wl }, "waist_mm": [w0, w0], "waist_z_mm": [0.0, 0.0],
            "m2": [1.0, 1.0], "polarization": {"type": "linear", "angle_deg": 0.0} })
}

fn det(x: f64, size: f64, n: usize) -> Value {
    json!({ "id": "D", "name": "D", "position": [x, 0.0, 0.0], "kind": "detector", "width_mm": size, "height_mm": size, "nx": n, "ny": n })
}

fn approx(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: got {a}, expected {b} ± {tol}");
}

#[test]
fn asl2520_qbfs_asphere_is_aberration_free_at_design_wavelength() {
    let (el, imp) = part("ASL2520-Zemax-ZMX.zmx", "ASL", 100.0);
    assert!(imp.missing_materials.is_empty(), "{:?}", imp.missing_materials);
    assert!(imp.notes.iter().any(|n| n.contains("C79-80 → Fused Silica")), "{:?}", imp.notes);
    let ElementKind::Assembly { surfaces, .. } = &imp.kind else { panic!() };
    assert!(surfaces[0].qbfs.is_some());
    approx(surfaces[1].semi_diameter_mm, 12.5, 1e-9, "S2 uses the mechanical semi-diameter (MEMA)");
    let (_, z1) = span(&imp);
    // Zemax image distance behind the plano surface: 9.8598362 mm (= the working distance, 9.9 mm)
    let focus = 100.0 + z1 + 9.8598362;
    let s = scene(json!([laser(405.0, 8.0), el, det(focus, 0.02, 201)]), json!({ "rays_per_source": 100000, "wave": {"enabled": false} }));
    let r = engine::simulate(&s).unwrap();
    let d = &r.detectors[0];
    // diffraction-limited Gaussian focus: w₀ = λf/(πw) ≈ 0.32 µm; aberrations would add tens of µm
    assert!(d.w_2sigma_mm[0] < 0.002 && d.w_2sigma_mm[1] < 0.002, "spot {:?} mm", d.w_2sigma_mm);
    assert!(d.fraction > 0.85, "power at focus {}", d.fraction);
}

#[test]
fn ax1220m_axicon_deflection() {
    let (el, imp) = part("AX1220M-Zemax-ZMX.zmx", "AX", 50.0);
    assert!(imp.missing_materials.is_empty(), "{:?}", imp.missing_materials);
    let (_, z1) = span(&imp);
    let h = 3.0;
    // single collimated ray at height h (world +Y = detector local x)
    let src = json!({ "id": "S", "name": "S", "position": [0.0, h, 0.0], "kind": "extended_source", "power_w": 1.0,
        "spectrum": { "kind": "monochromatic", "wl_nm": 632.8 }, "emitter": {"type": "point"}, "angular": {"type": "collimated"},
        "polarization": {"type": "linear", "angle_deg": 0.0}, "rays": 10 });
    let xd = 80.0;
    let s = scene(json!([src, el, det(xd, 20.0, 64)]), json!({ "rays_per_source": 10, "wave": {"enabled": false} }));
    let r = engine::simulate(&s).unwrap();
    let n = find("Fused Silica").unwrap().index(0.6328).re / find("Air").unwrap().index(0.6328).re;
    let alpha = 0.36397f64.atan(); // 20° cone (z = −tan α · r)
    let delta = (n * alpha.sin()).asin() - alpha;
    let x_exit = 50.0 + z1 - alpha.tan() * h;
    let y_expected = h - (xd - x_exit) * delta.tan();
    approx(r.detectors[0].centroid_mm[0], y_expected, 1e-6, "axicon ray height");
    approx(delta.to_degrees(), 9.89, 0.01, "deflection angle (sanity)");
    // a cone has no first-order optics: the caustic must stop there (no bogus focus / breakdown)
    let s = scene(json!([laser(632.8, 2.0), part("AX1220M-Zemax-ZMX.zmx", "AX", 100.0).0]), json!({ "rays_per_source": 1000, "wave": {"enabled": false} }));
    let r = engine::simulate(&s).unwrap();
    assert!(r.caustics[0].terminated_by.contains("conical"), "{}", r.caustics[0].terminated_by);
    assert_eq!(r.caustics[0].breakdown.as_ref().unwrap().level, "ok");
}

/// Follow one meridional ray (transmitted branch only) through the scene and return the
/// x position where it crosses the optical axis (y = 0) after the last surface.
fn axis_crossing(scene: &Scene, start: [f64; 3], dir: [f64; 3], wl_um: f64) -> f64 {
    use engine::math::{CVec3, Vec3};
    let world = engine::build::build(scene).unwrap();
    let d = Vec3::from_array(dir).normalize();
    let mut ray = engine::source::Ray {
        pos: Vec3::from_array(start), dir: d, wl: wl_um, e: CVec3::from_real(Vec3::Z), power: 1.0, launch_power: 1.0,
        opl: 0.0, medium: 0, depth: 0, order: 0, source: 0, record: false, kvec: None,
    };
    while let Some(hit) = world.nearest(ray.pos, ray.dir) {
        let s = &world.surfaces[hit.surf];
        let p = ray.pos + ray.dir * hit.t;
        ray.pos = p;
        let n = s.frame.to_world_dir(s.shape.normal(hit.p_local));
        let (sp, _) = engine::trace::interface_split(&world, &ray, hit.surf, n);
        let mut t = sp.t.expect("ray must be transmitted");
        t.pos = p;
        ray = t;
    }
    ray.pos.x - ray.pos.y * ray.dir.x / ray.dir.y
}

#[test]
fn aca254_air_spaced_doublet_matches_independent_trace() {
    let (el, imp) = part("ACA254-030-532-Zemax-ZMX.zmx", "ACA", 100.0);
    assert!(imp.missing_materials.is_empty());
    let (_, z1) = span(&imp);
    let s = scene(json!([el.clone()]), json!({}));
    // axis crossings behind the last vertex from an independent meridional trace of the
    // prescription (N-SF11 Sellmeier, indices relative to air) at 532 nm
    for (h, z) in [(0.1, 19.68888), (2.0, 19.66915), (4.0, 19.61621), (6.0, 19.55347), (8.0, 19.53842)] {
        let x = axis_crossing(&s, [0.0, h, 0.0], [1.0, 0.0, 0.0], 0.532);
        approx(x - (100.0 + z1), z, 1e-4, &format!("ACA254 crossing for h = {h} mm"));
    }
    // and the full simulation lets light through (four uncoated surfaces; THOR532 is encrypted)
    let focus = 100.0 + z1 + 19.55560443413;
    let s = scene(json!([laser(532.0, 6.0), el, det(focus, 0.1, 101)]), json!({ "rays_per_source": 50000, "wave": {"enabled": false} }));
    let r = engine::simulate(&s).unwrap();
    let n = find("N-SF11").unwrap().index_catalog(0.532).re;
    let rr = ((n - 1.0) / (n + 1.0)).powi(2);
    assert!(r.detectors[0].fraction > (1.0 - rr).powi(4) * 0.97, "transmitted {}", r.detectors[0].fraction);
}

#[test]
fn asl2520_axis_crossings_at_design_wavelength() {
    let (el, imp) = part("ASL2520-Zemax-ZMX.zmx", "ASL", 100.0);
    let (_, z1) = span(&imp);
    let s = scene(json!([el]), json!({}));
    for (h, z) in [(0.01, 9.8598), (3.0, 9.86015), (6.0, 9.86012), (10.0, 9.86009), (11.43, 9.86007)] {
        let x = axis_crossing(&s, [0.0, h, 0.0], [1.0, 0.0, 0.0], 0.405);
        approx(x - (100.0 + z1), z, 2e-4, &format!("ASL2520 crossing for h = {h} mm"));
    }
}

#[test]
fn map051919_matches_independent_trace() {
    let (el, imp) = part("MAP051919-A-Zemax-ZMX.zmx", "MAP", 100.0);
    assert!(imp.missing_materials.is_empty(), "{:?}", imp.missing_materials);
    let ElementKind::Assembly { surfaces, .. } = &imp.kind else { panic!() };
    assert_eq!(surfaces.len(), 6, "stop dummy dropped");
    assert_eq!(surfaces[0].material_after.as_deref(), Some("N-SF6HT"));
    assert_eq!(surfaces[1].material_after.as_deref(), Some("N-BAF10"));
    let (z0, z1) = span(&imp);
    let obj = 100.0 + z0 - 15.70937859976;
    let s = scene(json!([el]), json!({}));
    // point object at the Zemax object distance; image-side axis crossings (587.6 nm)
    for (deg, z) in [(3.0f64, 15.75087), (6.0, 15.66232), (10.0, 15.48909), (15.0, 15.36219)] {
        let a = deg.to_radians();
        let x = axis_crossing(&s, [obj, 0.0, 0.0], [a.cos(), a.sin(), 0.0], 0.5876);
        approx(x - (100.0 + z1), z, 1e-4, &format!("MAP051919 crossing for {deg}°"));
    }
}

#[test]
fn agf_catalogue_parses_schott_sellmeier() {
    let agf = "CC test catalogue\nNM N-BK7 2 517642 1.5168 64.17 0 0\nGC\nED 7.1 -30 70 2.51 0 0 0\nCD 1.03961212 0.00600069867 0.231792344 0.0200179144 1.01046945 103.560653 0 0 0 0\nTD 0 0 0 0 0 0 0\nOD 0 0 0 0 0 0\nLD 0.3 2.5\nIT 0.4 0.997 10\nIT 1.0 0.999 10\n";
    let imp = engine::import::parse_agf(agf, "test");
    assert_eq!(imp.materials.len(), 1);
    let m = &imp.materials[0];
    approx(m.index_catalog(0.5875618).re, 1.51680, 2e-5, "AGF N-BK7 nd");
    assert!(m.relative_to_air);
    approx(m.alpha_per_mm(0.4), -(0.997f64.ln()) / 10.0, 1e-12, "AGF internal transmittance");
}

/// Regression: LA1074 focusing in front of a 256² camera with ghost paths reaching it used to
/// take seconds (detector supersampling sized by the focused beam, applied to a wide ghost).
#[test]
fn la1074_near_focus_wave_is_fast_and_consistent() {
    let (el, _) = part("LA1074-ML-Zemax-ZMX.zmx", "LA", 130.0);
    let laser = json!({ "id": "L", "name": "L", "position": [0.0, 0.0, 0.0], "kind": "laser_source", "power_w": 0.001,
        "spectrum": {"kind": "gaussian", "center_nm": 632.816, "fwhm_nm": 0.002}, "waist_mm": [0.4, 0.4], "waist_z_mm": [0.0, 0.0],
        "m2": [1.0, 1.0], "polarization": {"type": "linear", "angle_deg": 0.0} });
    let cam = json!({ "id": "C", "name": "C", "position": [150.0, 0.0, 0.0], "kind": "detector", "width_mm": 10.0, "height_mm": 10.0, "nx": 256, "ny": 256 });
    let s = scene(json!([laser, el, cam]), json!({ "rays_per_source": 50000 }));
    let t = std::time::Instant::now();
    let r = engine::simulate(&s).unwrap();
    assert!(t.elapsed().as_secs_f64() < 3.0, "took {:?}", t.elapsed());
    let ray = r.detectors[0].power_w;
    let wave = r.wave.detectors[0].power_w;
    assert!((wave - ray).abs() < 0.02 * ray, "wave {wave} vs ray {ray}");
}
