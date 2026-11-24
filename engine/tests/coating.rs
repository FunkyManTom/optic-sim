//! Tabulated (measured) coatings in a trace, and the Thorlabs raw-data sheet interpreter.

use engine::import::{Cell, thorlabs_coating};
use engine::scene::{CurvePol, Scene, TabulatedKind};
use serde_json::json;

fn approx(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: got {a}, expected {b} ± {tol}");
}

fn t(s: &str) -> Cell {
    Cell::Text(s.into())
}

#[test]
fn thorlabs_sheet_layout() {
    // E02-like layout: two wavelength groups, AOI and polarisation in the headers, percent values
    let rows = vec![
        vec![t("Product Raw Data")],
        vec![t("Measured Reflectance"), t(""), t("Measured Reflectance of X")],
        vec![t(""), t(""), t("Wavelength (nm)"), t("% Reflectance (8°, Unpol.)"), t("Wavelength (nm)"), t("% Reflectance (45°, P-Pol.)"), t("% Reflectance (45°, S-Pol.)")],
        vec![t(""), t(""), Cell::Num(500.0), Cell::Num(99.0), Cell::Num(500.0), Cell::Num(97.0), Cell::Num(99.5)],
        vec![t(""), t(""), Cell::Num(0.0), Cell::Num(6.0)], // spurious λ = 0 row (seen in the YAG V-coat file)
        vec![t(""), t(""), Cell::Num(600.0), Cell::Num(98.0), Cell::Num(600.0), Cell::Num(96.0), Cell::Num(99.0)],
    ];
    // µm wavelengths, AOI from the sheet name, R and T from an HBSY-like layout
    let rows2 = vec![
        vec![t("Additional Information:")],
        vec![t(""), t(""), t(""), t("Reflectance, 45˚ AOI"), t(""), t(""), t("Transmission, 45˚ AOI")],
        vec![t(""), t(""), t("Wavelength (µm)"), t("% Reflectance, S-Polarized"), t(""), t(""), t("% Transmission, S-Polarized")],
        vec![t(""), t(""), Cell::Num(1.05), Cell::Num(99.0), t(""), t(""), Cell::Num(0.9)],
        vec![t(""), t(""), Cell::Num(1.08), Cell::Num(99.2), t(""), t(""), Cell::Num(0.7)],
    ];
    let c = thorlabs_coating("X", "test", TabulatedKind::Dielectric, &[("Reflectance".into(), rows), ("Polarization Data 1064 nm".into(), rows2)], None).unwrap();
    assert_eq!(c.curves.len(), 4, "{:#?}", c.curves);
    let unp = c.curves.iter().find(|k| k.pol == CurvePol::Unpolarized).unwrap();
    assert_eq!((unp.aoi_deg, unp.wl_nm.clone(), unp.r.clone()), (8.0, vec![500.0, 600.0], vec![0.99, 0.98]));
    let p45 = c.curves.iter().find(|k| k.pol == CurvePol::P).unwrap();
    assert_eq!(p45.aoi_deg, 45.0);
    let s_t = c.curves.iter().find(|k| k.pol == CurvePol::S && k.t.is_some()).unwrap();
    assert_eq!((s_t.aoi_deg, s_t.wl_nm[0]), (45.0, 1050.0));
    approx(s_t.t.as_ref().unwrap()[1], 0.007, 1e-12, "T as a fraction");
    // a missing AOI is an error unless a default is given
    let bare = vec![vec![t(""), t(""), t("Wavelength (nm)"), t("% Reflectance")], vec![t(""), t(""), Cell::Num(500.0), Cell::Num(1.0)], vec![t(""), t(""), Cell::Num(600.0), Cell::Num(2.0)]];
    assert!(thorlabs_coating("Y", "", TabulatedKind::Dielectric, &[("R".into(), bare.clone())], None).is_err());
    assert_eq!(thorlabs_coating("Y", "", TabulatedKind::Dielectric, &[("R".into(), bare)], Some(8.0)).unwrap().curves[0].aoi_deg, 8.0);
}

#[test]
fn tabulated_mirror_in_a_trace() {
    // Flat mirror at 45° with a measured 99 % (8°) / 99.5 % s, 97 % p (45°) coating: the leak
    // T = 1 − R reaches a detector behind it; accounting closes.
    let coat = json!({ "type": "tabulated", "name": "test HR", "kind": "dielectric", "curves": [
        { "aoi_deg": 8.0, "pol": "unpolarized", "wl_nm": [1000.0, 1100.0], "r": [0.99, 0.99] },
        { "aoi_deg": 45.0, "pol": "s", "wl_nm": [1000.0, 1100.0], "r": [0.995, 0.995] },
        { "aoi_deg": 45.0, "pol": "p", "wl_nm": [1000.0, 1100.0], "r": [0.97, 0.97] } ] });
    let scene = |pol_deg: f64, yaw: f64| -> Scene {
        serde_json::from_value(json!({ "ambient": "Vacuum", "settings": { "rays_per_source": 4000, "wave": {"enabled": false} }, "elements": [
            { "id": "L", "name": "L", "position": [0.0, 0.0, 0.0], "kind": "laser_source", "power_w": 1.0,
              "spectrum": { "kind": "monochromatic", "wl_nm": 1064.0 }, "waist_mm": [1.0, 1.0], "waist_z_mm": [0.0, 0.0],
              "m2": [1.0, 1.0], "polarization": {"type": "linear", "angle_deg": pol_deg} },
            { "id": "M", "name": "M", "position": [100.0, 0.0, 0.0], "yaw": yaw, "kind": "mirror", "diameter_mm": 25.4, "thickness_mm": 6.0,
              "substrate": "Fused Silica", "radius_mm": 1e30, "coating": coat, "back_coating": {"type": "ideal", "reflectance": 0.0} },
            { "id": "D", "name": "D", "position": [100.0, 100.0, 0.0], "yaw": 90.0, "kind": "detector", "width_mm": 20.0, "height_mm": 20.0, "nx": 8, "ny": 8 } ] })).unwrap()
    };
    // horizontal polarisation is p for a fold in the table plane
    let r = engine::simulate(&scene(0.0, -45.0)).unwrap();
    approx(r.detectors[0].fraction, 0.97, 1e-9, "p reflectance at 45°");
    assert!(r.accounting.unaccounted_w.abs() < 1e-12, "{}", r.accounting.unaccounted_w);
    let r = engine::simulate(&scene(90.0, -45.0)).unwrap();
    approx(r.detectors[0].fraction, 0.995, 1e-9, "s reflectance at 45°");
    assert!(!r.warnings.iter().any(|w| w.contains("outside its measured")), "45° is measured: {:?}", r.warnings);
    // 60° AOI: > 5° beyond the measured 8–45° → warning
    let r = engine::simulate(&scene(90.0, -60.0)).unwrap();
    assert!(r.warnings.iter().any(|w| w.contains("test HR") && w.contains("outside its measured")), "{:?}", r.warnings);
}
