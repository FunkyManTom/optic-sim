//! Validation of wave optics, imports, mesh obstruction and breakdown warnings.

use engine::material::find;
use engine::scene::Scene;
use serde_json::{Value, json};
use std::f64::consts::PI;

fn scene(elements: Value, settings: Value) -> Scene {
    serde_json::from_value(json!({ "ambient": "Vacuum", "elements": elements, "settings": settings })).unwrap()
}

fn laser(x: f64, wl: f64, w0: f64, m2: f64, spectrum: Option<Value>) -> Value {
    json!({ "id": "L", "name": "L", "position": [x, 0.0, 0.0], "kind": "laser_source", "power_w": 1.0,
            "spectrum": spectrum.unwrap_or(json!({ "kind": "monochromatic", "wl_nm": wl })), "waist_mm": [w0, w0], "waist_z_mm": [0.0, 0.0],
            "m2": [m2, m2], "polarization": {"type": "linear", "angle_deg": 0.0} })
}

fn det(id: &str, pos: [f64; 3], yaw: f64, w: f64, h: f64, nx: usize, ny: usize) -> Value {
    json!({ "id": id, "name": id, "position": pos, "yaw": yaw, "kind": "detector", "width_mm": w, "height_mm": h, "nx": nx, "ny": ny })
}

fn approx(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: got {a}, expected {b} ± {tol}");
}

fn wave_det<'a>(r: &'a engine::SimResult, id: &str) -> &'a engine::wave::WaveDetector {
    r.wave.detectors.iter().find(|d| d.id == id).unwrap_or_else(|| panic!("no wave result for {id}: {:?}", r.warnings))
}

#[test]
fn wave_gaussian_free_space() {
    let (w0, wl, z) = (0.5, 1064.0, 800.0);
    let s = scene(json!([laser(0.0, wl, w0, 1.0, None), det("D", [z, 0.0, 0.0], 0.0, 8.0, 8.0, 161, 161)]), json!({ "rays_per_source": 2000 }));
    let r = engine::simulate(&s).unwrap();
    let d = wave_det(&r, "D");
    let zr = PI * w0 * w0 / (wl * 1e-6);
    let w = w0 * (1.0 + (z / zr).powi(2)).sqrt();
    approx(d.w_2sigma_mm[0], w, 0.01 * w, "wave w(z)");
    approx(d.power_w, 1.0, 0.01, "wave power");
}

#[test]
fn wave_partially_coherent_m2() {
    let (w0, wl, z, m2) = (0.5, 1064.0, 800.0, 2.0);
    let s = scene(
        json!([laser(0.0, wl, w0, m2, None), det("D", [z, 0.0, 0.0], 0.0, 12.0, 12.0, 121, 121)]),
        json!({ "rays_per_source": 2000, "wave": { "realizations": 96 } }),
    );
    let r = engine::simulate(&s).unwrap();
    let d = wave_det(&r, "D");
    let zr = PI * w0 * w0 / (m2 * wl * 1e-6);
    let w = w0 * (1.0 + (z / zr).powi(2)).sqrt();
    approx(d.w_2sigma_mm[0], w, 0.08 * w, "GSM wave w(z) (Monte-Carlo realisations)");
}

#[test]
fn wave_lens_focus() {
    let (wl, w0, r1, ct, lens_x) = (632.8, 1.0, 51.5, 4.0, 100.0);
    let ng = find("N-BK7").unwrap().index(wl * 1e-3).re;
    let phi = (ng - 1.0) / r1;
    let (a, b, cc, d) = (1.0 - (ct / ng) * phi, ct / ng, -phi, 1.0);
    let zr = PI * w0 * w0 / (wl * 1e-6);
    let q_in = num_complex::Complex64::new(lens_x - ct / 2.0, zr);
    let q_out = (q_in * a + b) / (q_in * cc + d);
    let w_focus = (q_out.im * wl * 1e-6 / PI).sqrt();
    let focus_x = lens_x + ct / 2.0 - q_out.re;
    let s = scene(
        json!([
            laser(0.0, wl, w0, 1.0, None),
            { "id": "lens", "name": "lens", "position": [lens_x, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4,
              "center_thickness_mm": ct, "material": "N-BK7", "r1_mm": r1, "r2_mm": 1e30,
              "coating1": {"type": "ideal", "reflectance": 0.0}, "coating2": {"type": "ideal", "reflectance": 0.0} },
            det("D", [focus_x, 0.0, 0.0], 0.0, 0.12, 0.12, 121, 121)
        ]),
        json!({ "rays_per_source": 2000 }),
    );
    let r = engine::simulate(&s).unwrap();
    let dd = wave_det(&r, "D");
    approx(dd.w_2sigma_mm[0], w_focus, 0.03 * w_focus, "wave focal spot");
    approx(dd.power_w, 1.0, 0.02, "wave power through lens");
}

#[test]
fn wave_slit_fraunhofer() {
    // Wide collimated beam through a 0.2 mm slit; far field at 2 m: zeros at x = mλz/a.
    let (wl, a, z) = (632.8, 0.2, 2000.0);
    let s = scene(
        json!([
            laser(0.0, wl, 3.0, 1.0, None),
            { "id": "slit", "name": "slit", "position": [50.0, 0.0, 0.0], "kind": "aperture", "outer_mm": 40.0,
              "hole": {"type": "rect", "width_mm": a, "height_mm": 20.0} },
            det("D", [50.0 + z, 0.0, 0.0], 0.0, 40.0, 1.0, 801, 1)
        ]),
        json!({ "rays_per_source": 2000, "wave": { "grid": 512 } }),
    );
    let r = engine::simulate(&s).unwrap();
    let d = wave_det(&r, "D");
    let irr = &d.irradiance;
    let px = 40.0 / 801.0;
    let x_of = |i: usize| ((i as f64 + 0.5) / 801.0 - 0.5) * 40.0;
    let x0 = wl * 1e-6 * z / a; // 6.33 mm
    // the slit's long axis is vertical; diffraction spreads horizontally (local x)
    let lo = ((x0 * 0.75) / px + 400.0) as usize;
    let hi = ((x0 * 1.25) / px + 400.0) as usize;
    let imin = (lo..hi).min_by(|i, j| irr[*i].partial_cmp(&irr[*j]).unwrap()).unwrap();
    approx(x_of(imin), x0, 0.03 * x0, "first diffraction zero");
    let peak = irr[400];
    assert!(irr[imin] < 0.02 * peak, "zero depth {} vs peak {}", irr[imin], peak);
    // secondary maximum near 1.43 π / (π a / λz) with relative intensity 0.0472
    let i2 = (((1.4303 * x0) / px + 400.0) as usize - 6..((1.4303 * x0) / px + 400.0) as usize + 6).map(|i| irr[i]).fold(0.0, f64::max);
    approx(i2 / peak, 0.0472, 0.006, "sinc² first side lobe");
}

fn michelson(delta: f64, spectrum: Option<Value>) -> f64 {
    let s = scene(
        json!([
            laser(0.0, 632.8, 0.5, 1.0, spectrum),
            { "id": "bs", "name": "bs", "position": [50.0, 0.0, 0.0], "kind": "beamsplitter_cube", "size_mm": 12.7,
              "material": "N-BK7", "coating": {"type": "ideal", "reflectance": 0.5}, "face_coating": {"type": "ideal", "reflectance": 0.0} },
            { "id": "m1", "name": "m1", "position": [100.0, 0.0, 0.0], "yaw": 0.0, "kind": "mirror", "diameter_mm": 25.4, "thickness_mm": 6.0,
              "substrate": "N-BK7", "radius_mm": 1e30, "coating": {"type": "ideal", "reflectance": 1.0} },
            { "id": "m2", "name": "m2", "position": [50.0, 50.0 + delta, 0.0], "yaw": 90.0, "kind": "mirror", "diameter_mm": 25.4, "thickness_mm": 6.0,
              "substrate": "N-BK7", "radius_mm": 1e30, "coating": {"type": "ideal", "reflectance": 1.0} },
            det("D", [50.0, -40.0, 0.0], -90.0, 6.0, 6.0, 61, 61)
        ]),
        json!({ "rays_per_source": 2000, "wave": { "grid": 128 } }),
    );
    let r = engine::simulate(&s).unwrap();
    wave_det(&r, "D").power_w
}

#[test]
fn michelson_interference() {
    let lam = 632.8e-6;
    let p: Vec<f64> = (0..4).map(|k| michelson(k as f64 * lam / 8.0, None)).collect();
    // complementary: P(Δ) + P(Δ + λ/4) = 1 (output port gets 1/2 (1 + cos))
    approx(p[0] + p[2], 1.0, 0.03, "complementary fringe powers 0, λ/4");
    approx(p[1] + p[3], 1.0, 0.03, "complementary fringe powers λ/8, 3λ/8");
    eprintln!("michelson powers {p:?}");
    let vis = (p.iter().cloned().fold(0.0, f64::max) - p.iter().cloned().fold(1.0, f64::min)) / 1.0;
    assert!(vis > 0.98, "fringe modulation {vis} ({p:?})");
}

#[test]
fn temporal_coherence() {
    // Gaussian line with coherence length 2 mm (Mandel). OPD = 2Δ.
    let lc = 2.0;
    let fwhm = (2.0 * 2f64.ln() / PI).sqrt() * 632.8 * 632.8 / (lc * 1e6);
    let sp = json!({ "kind": "gaussian", "center_nm": 632.8, "fwhm_nm": fwhm });
    let lam = 632.8e-6;
    let vis = |base: f64| {
        let p: Vec<f64> = (0..4).map(|k| michelson(base + k as f64 * lam / 8.0, Some(sp.clone()))).collect();
        let mx = p.iter().cloned().fold(0.0, f64::max);
        let mn = p.iter().cloned().fold(1.0, f64::min);
        (mx - mn) / (mx + mn)
    };
    let v_close = vis(0.005); // OPD 0.01 mm ≪ Lc
    let v_far = vis(10.0); // OPD 20 mm ≫ Lc
    assert!(v_close > 0.9, "visibility at small OPD: {v_close}");
    assert!(v_far < 0.25, "visibility at OPD ≫ Lc: {v_far}");
}

#[test]
fn zmx_import_and_focus() {
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/LA1074-ML-Zemax-ZMX.zmx")).unwrap();
    let text = engine::import::decode_text(&bytes);
    let imp = engine::import::parse_zmx(&text, &[]).unwrap();
    assert_eq!(imp.part_number, "LA1074-ML");
    assert!(imp.missing_materials.is_empty());
    let engine::scene::ElementKind::Assembly { surfaces, .. } = &imp.kind else { panic!() };
    assert_eq!(surfaces.len(), 2);
    approx(surfaces[0].radius_mm, 10.3, 1e-9, "R1");
    approx(surfaces[1].z_mm - surfaces[0].z_mm, 3.98, 1e-12, "thickness");
    approx(surfaces[0].semi_diameter_mm, 6.35, 1e-12, "semi-diameter");
    assert_eq!(surfaces[0].material_after.as_deref(), Some("N-BK7"));
    approx(imp.primary_wavelength_nm.unwrap(), 587.6, 1e-9, "primary λ");

    // place it and check the paraxial back focal distance from the caustic
    let mut el = serde_json::to_value(&imp.kind).unwrap();
    el["id"] = json!("LA1074");
    el["name"] = json!("LA1074");
    el["position"] = json!([100.0, 0.0, 0.0]);
    let s = scene(json!([laser(0.0, 587.6, 0.5, 1.0, None), el]), json!({ "rays_per_source": 1000 }));
    let r = engine::simulate(&s).unwrap();
    let n = find("N-BK7").unwrap().index(0.5876).re;
    let f = 10.3 / (n - 1.0);
    let bfl = f - 3.98 / n; // from the flat back surface
    let back_vertex = 100.0 + 3.98 / 2.0;
    let wx = r.caustics[0].waists.iter().find(|w| w.axis.starts_with('x')).unwrap();
    // waist of a 0.5 mm beam sits within ~zR²/f of the paraxial focus; check vs Gaussian ABCD
    let zr = PI * 0.25 / (587.6e-6);
    let phi = (n - 1.0) / 10.3;
    let (a, b, cc, d) = (1.0 - (3.98 / n) * phi, 3.98 / n, -phi, 1.0);
    let q_in = num_complex::Complex64::new(100.0 - 1.99, zr);
    let q_out = (q_in * a + b) / (q_in * cc + d);
    approx(wx.pos[0], back_vertex - q_out.re, 0.02, "imported lens waist position");
    assert!((wx.pos[0] - (back_vertex + bfl)).abs() < 0.5, "near the paraxial BFL");
}

#[test]
fn mesh_obstruction_blocks() {
    // a square plate mesh (2 triangles) in front of a window assembly, covering the beam
    let mesh = json!({ "name": "plate", "role": "absorber", "material": "anodised Al",
        "positions": [-5.0, -5.0, -10.0, 5.0, -5.0, -10.0, 5.0, 5.0, -10.0, -5.0, 5.0, -10.0], "indices": [0, 1, 2, 0, 2, 3] });
    let asm = json!({ "id": "A", "name": "A", "position": [50.0, 0.0, 0.0], "kind": "assembly",
        "surfaces": [ { "z_mm": -1.0, "radius_mm": 1e30, "semi_diameter_mm": 10.0, "material_after": "Fused Silica" },
                      { "z_mm": 1.0, "radius_mm": 1e30, "semi_diameter_mm": 10.0 } ],
        "meshes": [mesh] });
    let s = scene(json!([laser(0.0, 1064.0, 1.0, 1.0, None), asm, det("D", [120.0, 0.0, 0.0], 0.0, 20.0, 20.0, 8, 8)]), json!({ "rays_per_source": 5000 }));
    let r = engine::simulate(&s).unwrap();
    // the mesh is 10 × 10 mm, the 1 mm beam is fully inside it
    let a = r.elements.iter().find(|e| e.id == "A").unwrap();
    approx(a.absorbed_fraction, 1.0, 1e-9, "mount absorbs the beam");
    assert!(r.detectors[0].power_w < 1e-12);
}

#[test]
fn transmission_import_inverts_fresnel() {
    let bk7 = find("N-BK7").unwrap();
    let wl = [400.0, 500.0, 600.0, 800.0];
    let tau = [0.90, 0.97, 0.99, 0.995];
    let t: Vec<f64> = wl
        .iter()
        .zip(tau)
        .map(|(w, ti)| {
            let n = bk7.index_catalog(w * 1e-3).re; // measured in air
            let r = ((n - 1.0) / (n + 1.0)).powi(2);
            100.0 * ti * (1.0 - r).powi(2) / (1.0 - r * r * ti * ti)
        })
        .collect();
    let imp = engine::import::transmission_to_material(&bk7, 10.0, &wl, &t, "test").unwrap();
    for (row, ti) in imp.rows.iter().zip(tau) {
        approx(row[3], ti, 1e-9, "recovered internal transmittance");
    }
    // α from 10 mm τ = 0.90 at 400 nm
    approx(imp.material.alpha_per_mm(0.4), -(0.9f64.ln()) / 10.0, 1e-9, "α");
}

#[test]
fn keplerian_breakdown_warning() {
    // 10 mJ, 10 ns, 10 Hz Nd:YAG (0.1 W average) through a Keplerian 2× expander: internal air focus
    let laser = json!({ "id": "L", "name": "L", "position": [0.0, 0.0, 0.0], "kind": "laser_source", "power_w": 0.1,
        "spectrum": { "kind": "monochromatic", "wl_nm": 1064.0 }, "waist_mm": [3.0, 3.0], "waist_z_mm": [0.0, 0.0], "m2": [1.2, 1.2],
        "polarization": {"type": "linear", "angle_deg": 0.0},
        "emission": { "type": "pulsed", "duration_s": 1e-8, "rep_rate_hz": 10.0 } });
    let lens = |x: f64, r: f64| json!({ "id": format!("L{x}"), "name": "lens", "position": [x, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4,
        "center_thickness_mm": 4.0, "material": "N-BK7", "r1_mm": r, "r2_mm": 1e30 });
    let s: Scene = serde_json::from_value(json!({ "ambient": "Air", "elements": [laser, lens(50.0, 25.8), lens(150.0, 51.5)],
        "settings": { "rays_per_source": 1000 } })).unwrap();
    let r = engine::simulate(&s).unwrap();
    let b = r.caustics[0].breakdown.as_ref().unwrap();
    assert_eq!(b.level, "likely", "{b:?}");
    assert!(b.max_at_pos[0] > 50.0 && b.max_at_pos[0] < 150.0, "hot spot between the lenses: {:?}", b.max_at_pos);
    assert!(r.warnings.iter().any(|w| w.contains("AIR BREAKDOWN")));
    // the same beam CW at 0.1 W is harmless
    let mut s2 = s.clone();
    if let engine::scene::ElementKind::LaserSource { emission, .. } = &mut s2.elements[0].kind {
        *emission = engine::scene::Emission::Cw;
    }
    let r2 = engine::simulate(&s2).unwrap();
    assert_eq!(r2.caustics[0].breakdown.as_ref().unwrap().level, "ok");
}

#[test]
fn aberrated_focus_converges_and_warns() {
    // f/1.6 Thorlabs LA1074 with a 2 mm beam: strong spherical aberration.
    let bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/LA1074-ML-Zemax-ZMX.zmx")).unwrap();
    let imp = engine::import::parse_zmx(&engine::import::decode_text(&bytes), &[]).unwrap();
    let mut el = serde_json::to_value(&imp.kind).unwrap();
    el["id"] = json!("LA");
    el["name"] = json!("LA");
    el["position"] = json!([100.0, 0.0, 0.0]);
    let run = |grid: usize| {
        let s = scene(json!([laser(0.0, 632.8, 2.0, 1.0, None), el.clone(), det("D", [119.36, 0.0, 0.0], 0.0, 1.0, 1.0, 101, 101)]), json!({ "rays_per_source": 20000, "wave": {"max_paths": 1, "grid": grid} }));
        engine::simulate(&s).unwrap()
    };
    let coarse = run(256);
    assert!(coarse.wave.warnings.iter().any(|w| w.contains("strongly aberrated")), "{:?}", coarse.wave.warnings);
    let fine = run(2048);
    assert!(!fine.wave.warnings.iter().any(|w| w.contains("strongly aberrated")), "{:?}", fine.wave.warnings);
    // power through the lens (single transmitted path, both Fresnel surfaces) lands on the 1 mm detector
    let ray = fine.detectors[0].power_w;
    approx(fine.wave.detectors[0].power_w, ray, 0.015, "converged coherent power vs ray trace");
}

/// Regression: the "Beam expander + fold + dump" example (finite linewidth, M² = 1.2, ghost
/// paths between the lenses) used to schedule 48 λ × 12 realisations and effectively never
/// finished. It must complete quickly and agree with the ray trace on the main beam.
#[test]
fn beam_expander_example_completes_quickly() {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/beam_expander_example.json")).unwrap();
    let mut s: Scene = serde_json::from_str(&text).unwrap();
    s.settings.rays_per_source = 20000;
    let t = std::time::Instant::now();
    let r = engine::simulate(&s).unwrap();
    let secs = t.elapsed().as_secs_f64();
    assert!(secs < 20.0, "took {secs:.1} s");
    let ray = &r.detectors[0];
    let wave = wave_det(&r, &ray.id);
    approx(wave.power_w, ray.power_w, 0.02 * ray.power_w, "coherent vs ray power on the probe");
    approx(wave.w_2sigma_mm[0], ray.w_2sigma_mm[0], 0.04 * ray.w_2sigma_mm[0], "beam radius on the probe");
    // ghost paths between the lenses are far beyond the coherence length → separate groups
    assert!(r.warnings.iter().any(|w| w.contains("mutually incoherent")), "{:?}", r.warnings);
    assert!(!r.warnings.iter().any(|w| w.contains("field grid of ≥")), "main beam must not be flagged: {:?}", r.warnings);
}

#[test]
fn simulation_can_be_cancelled() {
    let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/beam_expander_example.json")).unwrap();
    let s: Scene = serde_json::from_str(&text).unwrap();
    let t = std::time::Instant::now();
    let r = engine::simulate_cancellable(&s, &|| true);
    assert_eq!(r.err().as_deref(), Some("cancelled"));
    // ~3 ms when run alone; generous bound because tests run in parallel
    assert!(t.elapsed().as_secs_f64() < 5.0, "cancel took {:?}", t.elapsed());
}
