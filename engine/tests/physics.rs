//! Physics validation against analytic / literature values.

use engine::material::find;
use engine::math::{C64, c};
use engine::scene::Scene;
use engine::spectrum::Spectrum;
use engine::thinfilm::{fresnel, tmm};
use serde_json::{Value, json};
use std::f64::consts::PI;

/// Absolute index (the scenes in these tests use a vacuum ambient).
fn na(name: &str, wl_nm: f64) -> f64 {
    find(name).unwrap().index(wl_nm * 1e-3).re
}

fn n(name: &str, wl_nm: f64) -> f64 {
    find(name).unwrap().index_catalog(wl_nm * 1e-3).re
}

fn scene(elements: Value, settings: Value) -> Scene {
    serde_json::from_value(json!({ "ambient": "Vacuum", "elements": elements, "settings": settings })).unwrap()
}

fn laser(id: &str, x: f64, wl: f64, w0: f64, wz: f64, m2: f64, pol: Value) -> Value {
    json!({ "id": id, "name": id, "position": [x, 0.0, 0.0], "kind": "laser_source", "power_w": 1.0,
            "spectrum": { "kind": "monochromatic", "wl_nm": wl }, "waist_mm": [w0, w0], "waist_z_mm": [wz, wz],
            "m2": [m2, m2], "polarization": pol })
}

fn detector(id: &str, pos: [f64; 3], yaw: f64, size: f64, npx: usize) -> Value {
    json!({ "id": id, "name": id, "position": pos, "yaw": yaw, "kind": "detector", "width_mm": size, "height_mm": size, "nx": npx, "ny": npx })
}

fn approx(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: got {a}, expected {b} ± {tol}");
}

#[test]
fn glass_indices_match_datasheets() {
    // nd at the helium d line (587.5618 nm), SCHOTT datasheets
    approx(n("N-BK7", 587.5618), 1.51680, 2e-5, "N-BK7 nd");
    approx(n("N-SF11", 587.5618), 1.78472, 2e-5, "N-SF11 nd");
    approx(n("N-SF6", 587.5618), 1.80518, 2e-5, "N-SF6 nd");
    approx(n("N-F2", 587.5618), 1.62004, 2e-5, "N-F2 nd");
    approx(n("N-BAF10", 587.5618), 1.67003, 2e-5, "N-BAF10 nd");
    approx(n("Fused Silica", 587.5618), 1.45846, 5e-5, "fused silica nd");
    approx(n("CaF2", 587.5618), 1.43385, 5e-5, "CaF2 nd");
    approx(n("Water", 589.3), 1.3330, 6e-4, "water nD");
    approx(find("Air").unwrap().index(0.5893).re - 1.0, 2.77e-4, 3e-6, "air n-1");
    approx(n("ZnSe", 10600.0), 2.403, 3e-3, "ZnSe @10.6um");
}

#[test]
fn birefringent_crystals() {
    let q = find("Crystal Quartz").unwrap();
    let (no, ne) = (q.index_catalog(0.5893).re, q.extraordinary.as_ref().unwrap().index(0.5893).re);
    approx(no, 1.5443, 3e-4, "quartz no");
    approx(ne, 1.5534, 3e-4, "quartz ne");
    let ca = find("Calcite").unwrap();
    approx(ca.index_catalog(0.5893).re, 1.6584, 5e-4, "calcite no");
    approx(ca.extraordinary.as_ref().unwrap().index(0.5893).re, 1.4864, 5e-4, "calcite ne");
    let sa = find("Sapphire").unwrap();
    approx(sa.index_catalog(0.5893).re, 1.768, 1e-3, "sapphire no");
}

fn normal_r(name: &str, wl_nm: f64) -> f64 {
    let m = find(name).unwrap().index(wl_nm * 1e-3);
    fresnel(c(1.0, 0.0), m, 1.0, wl_nm * 1e-3).big_rs
}

#[test]
fn metal_reflectance() {
    // Bulk normal-incidence reflectance (Palik / Rakić data ranges)
    let ag = normal_r("Silver", 633.0);
    assert!(ag > 0.96 && ag < 0.995, "Ag 633: {ag}");
    let au = normal_r("Gold", 633.0);
    assert!(au > 0.92 && au < 0.97, "Au 633: {au}");
    let au_blue = normal_r("Gold", 450.0);
    assert!(au_blue < 0.45, "Au 450 (interband absorption): {au_blue}");
    let al = normal_r("Aluminium", 633.0);
    assert!(al > 0.88 && al < 0.93, "Al 633: {al}");
    let ag_blue = normal_r("Silver", 450.0);
    assert!(ag_blue > 0.95, "Ag 450: {ag_blue}");
    let cu = normal_r("Copper", 1064.0);
    assert!(cu > 0.95, "Cu 1064: {cu}");
}

#[test]
fn fresnel_basics() {
    let n2 = c(1.5, 0.0);
    let f = fresnel(c(1.0, 0.0), n2, 1.0, 0.5);
    approx(f.big_rs, 0.04, 1e-12, "R normal");
    approx(f.big_rs + f.big_ts, 1.0, 1e-12, "R+T s normal");
    let tb = 1.5f64.atan();
    let f = fresnel(c(1.0, 0.0), n2, tb.cos(), 0.5);
    assert!(f.big_rp < 1e-20, "Brewster Rp {}", f.big_rp);
    for k in 0..89 {
        let th = (k as f64).to_radians();
        let f = fresnel(c(1.0, 0.0), n2, th.cos(), 0.5);
        approx(f.big_rs + f.big_ts, 1.0, 1e-12, "energy s");
        approx(f.big_rp + f.big_tp, 1.0, 1e-12, "energy p");
        // analytic Rs
        let tt = (th.sin() / 1.5).asin();
        let rs = if k == 0 { 0.04 } else { ((th - tt).sin() / (th + tt).sin()).powi(2) };
        approx(f.big_rs, rs, 1e-12, "Rs analytic");
    }
    // TIR from glass
    let crit = (1.0f64 / 1.5).asin();
    let f = fresnel(n2, c(1.0, 0.0), (crit + 0.01).cos(), 0.5);
    approx(f.big_rs, 1.0, 1e-12, "TIR Rs");
    approx(f.big_rp, 1.0, 1e-12, "TIR Rp");
    approx(f.big_ts, 0.0, 1e-12, "TIR Ts");
}

#[test]
fn thin_film_quarter_wave() {
    let wl = 0.55;
    let ns: f64 = 1.52;
    let nc = ns.sqrt();
    let d = wl / (4.0 * nc);
    let f = tmm(&[c(1.0, 0.0), c(nc, 0.0), c(ns, 0.0)], &[d], 1.0, wl);
    assert!(f.big_rs < 1e-20, "ideal V-coat R = {}", f.big_rs);
    // (HL)^N H high reflector: R = ((n0 − Y)/(n0 + Y))², Y = (nH/nL)^{2N} nH²/ns
    let (nh, nl, nsub) = (2.3, 1.38, 1.52);
    let npairs = 6;
    let mut ns_list: Vec<C64> = vec![c(1.0, 0.0)];
    let mut ds = vec![];
    for _ in 0..npairs {
        ns_list.push(c(nh, 0.0));
        ds.push(wl / (4.0 * nh));
        ns_list.push(c(nl, 0.0));
        ds.push(wl / (4.0 * nl));
    }
    ns_list.push(c(nh, 0.0));
    ds.push(wl / (4.0 * nh));
    ns_list.push(c(nsub, 0.0));
    let f = tmm(&ns_list, &ds, 1.0, wl);
    let y = (nh / nl).powi(2 * npairs) * nh * nh / nsub;
    approx(f.big_rs, ((1.0 - y) / (1.0 + y)).powi(2), 1e-10, "HR stack");
    approx(f.big_rs + f.big_ts, 1.0, 1e-10, "lossless stack energy");
    // zero-thickness layer is invisible
    let a = tmm(&[c(1.0, 0.0), c(2.0, 0.0), c(1.5, 0.0)], &[0.0], 0.7, wl);
    let b = fresnel(c(1.0, 0.0), c(1.5, 0.0), 0.7, wl);
    approx(a.big_rp, b.big_rp, 1e-12, "zero layer");
}

#[test]
fn stack_formula_parser() {
    let s = engine::build::parse_stack("(HL)^3 2H 0.5L").unwrap();
    assert_eq!(s.len(), 8);
    assert_eq!(s[6], ('H', 2.0));
    assert_eq!(s[7], ('L', 0.5));
}

#[test]
fn gaussian_free_space_propagation() {
    // M² = 1.5 beam, waist at the source; second-moment radius at z must follow w0√(1+(z/zR)²).
    let (w0, wl, m2, z) = (0.5, 1064.0, 1.5, 800.0);
    let s = scene(
        json!([laser("L", 0.0, wl, w0, 0.0, m2, json!({"type": "linear", "angle_deg": 0.0})), detector("D", [z, 0.0, 0.0], 0.0, 12.0, 64)]),
        json!({ "rays_per_source": 400000 }),
    );
    let r = engine::simulate(&s).unwrap();
    let zr = PI * w0 * w0 / (m2 * wl * 1e-6);
    let w = w0 * (1.0 + (z / zr).powi(2)).sqrt();
    let d = &r.detectors[0];
    approx(d.w_2sigma_mm[0], w, 0.006 * w, "ray-traced w(z) x");
    approx(d.w_2sigma_mm[1], w, 0.006 * w, "ray-traced w(z) y");
    approx(d.fraction, 1.0, 1e-9, "all power on detector");
    // caustic (second-moment matrix propagation)
    let c0 = &r.caustics[0];
    let last = c0.samples.iter().filter(|s| s.s <= z).last().unwrap();
    approx(last.wx, w0 * (1.0 + (last.s / zr).powi(2)).sqrt(), 1e-6, "caustic w(z)");
}

#[test]
fn lens_focus_matches_abcd() {
    // Plano-convex N-BK7, R1 = 51.5 mm, ct = 4 mm, collimated 1 mm beam at 632.8 nm, in vacuum.
    let (wl, w0, r1, ct, lens_x) = (632.8, 1.0, 51.5, 4.0, 100.0);
    let ng = na("N-BK7", wl);
    // Paraxial ABCD of the thick lens (vertex to vertex), then Gaussian q propagation.
    let phi = (ng - 1.0) / r1;
    let (a, b, cc, d) = (1.0 - (ct / ng) * phi, ct / ng, -phi, 1.0);
    let zr = PI * w0 * w0 / (wl * 1e-6);
    let q_in = C64::new(lens_x - ct / 2.0, zr); // waist at the source, distance to first vertex
    let q_out = (q_in * a + b) / (q_in * cc + d);
    let z_waist = -q_out.re; // after the back vertex
    let zr_out = q_out.im;
    let w_focus = (zr_out * wl * 1e-6 / PI).sqrt();
    let focus_x = lens_x + ct / 2.0 + z_waist;

    let s = scene(
        json!([
            laser("L", 0.0, wl, w0, 0.0, 1.0, json!({"type": "linear", "angle_deg": 0.0})),
            { "id": "lens", "name": "lens", "position": [lens_x, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4,
              "center_thickness_mm": ct, "material": "N-BK7", "r1_mm": r1, "r2_mm": 1e30,
              "coating1": {"type": "ideal", "reflectance": 0.0}, "coating2": {"type": "ideal", "reflectance": 0.0} },
            detector("D", [focus_x, 0.0, 0.0], 0.0, 0.3, 151)
        ]),
        json!({ "rays_per_source": 400000 }),
    );
    let r = engine::simulate(&s).unwrap();
    let c0 = &r.caustics[0];
    let wx = c0.waists.iter().find(|w| w.axis.starts_with('x')).expect("waist found");
    let wx_s = wx.s;
    approx(wx_s, focus_x, 0.05, "caustic waist position");
    approx(wx.w0_mm, w_focus, 0.005 * w_focus, "caustic waist radius");
    let d = &r.detectors[0];
    approx(d.w_2sigma_mm[0], w_focus, 0.03 * w_focus, "ray-traced focal spot (incl. aberrations)");
    approx(d.fraction, 1.0, 1e-6, "power through ideal-AR lens");
}

#[test]
fn energy_is_conserved() {
    let s = scene(
        json!([
            laser("L", 0.0, 1064.0, 1.0, 0.0, 1.0, json!({"type": "unpolarized"})),
            { "id": "lens", "name": "lens", "position": [50.0, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4,
              "center_thickness_mm": 5.0, "material": "N-BK7", "r1_mm": 50.0, "r2_mm": -50.0 },
            { "id": "dump", "name": "dump", "position": [200.0, 0.0, 0.0], "kind": "beam_dump", "width_mm": 40.0,
              "height_mm": 40.0, "depth_mm": 20.0, "thermal_material": "Aluminium 6061, black anodised" }
        ]),
        json!({ "rays_per_source": 20000, "min_relative_power": 1e-9 }),
    );
    let r = engine::simulate(&s).unwrap();
    let a = &r.accounting;
    approx(a.launched_w, 1.0, 1e-9, "launched");
    assert!(a.unaccounted_w.abs() < 1e-9, "unaccounted {}", a.unaccounted_w);
    // Uncoated lens: two surfaces with R ≈ 4.2 % → transmission to the dump ≈ (1-R)²/(1-R²) incoherently.
    let rr = fresnel(c(1.0, 0.0), c(na("N-BK7", 1064.0), 0.0), 1.0, 1.064).big_rs;
    let dump = r.elements.iter().find(|e| e.id == "dump").unwrap().absorbed_w;
    approx(dump, (1.0 - rr) / (1.0 + rr), 2e-3, "dump power (incoherent double-pass ghosts)");
}

#[test]
fn brewster_window() {
    let ng = na("N-BK7", 632.8);
    let tb = ng.atan().to_degrees();
    let mk = |pol: f64| {
        scene(
            json!([
                laser("L", 0.0, 632.8, 0.5, 0.0, 1.0, json!({"type": "linear", "angle_deg": pol})),
                { "id": "w", "name": "w", "position": [50.0, 0.0, 0.0], "yaw": tb, "kind": "lens", "diameter_mm": 25.4,
                  "center_thickness_mm": 3.0, "material": "N-BK7", "r1_mm": 1e30, "r2_mm": 1e30 },
                detector("D", [150.0, 0.0, 0.0], 0.0, 20.0, 16)
            ]),
            json!({ "rays_per_source": 2000, "min_relative_power": 1e-12 }),
        )
    };
    let p = engine::simulate(&mk(0.0)).unwrap();
    assert!(p.detectors[0].fraction > 1.0 - 1e-6, "p-pol through Brewster window: {}", p.detectors[0].fraction);
    let s = engine::simulate(&mk(90.0)).unwrap();
    let rs = fresnel(c(1.0, 0.0), c(ng, 0.0), tb.to_radians().cos(), 0.6328).big_rs;
    approx(s.detectors[0].fraction, (1.0 - rs) / (1.0 + rs), 1e-5, "s-pol incoherent plate transmission");
}

#[test]
fn waveplates_and_polarizer() {
    let wl = 632.8;
    let q = find("Crystal Quartz").unwrap();
    let dn = q.index_e(wl * 1e-3).unwrap().re - q.index(wl * 1e-3).re;
    let mk = |retard_waves: f64, extra: Value| {
        let t = retard_waves * wl * 1e-6 / dn;
        let mut els = vec![
            laser("L", 0.0, wl, 0.5, 0.0, 1.0, json!({"type": "linear", "angle_deg": 0.0})),
            json!({ "id": "wp", "name": "wp", "position": [50.0, 0.0, 0.0], "kind": "waveplate", "diameter_mm": 12.7,
                    "thickness_mm": t, "material": "Crystal Quartz", "axis_deg": 45.0, "coating": {"type": "ideal", "reflectance": 0.0} }),
            detector("D", [150.0, 0.0, 0.0], 0.0, 20.0, 16),
        ];
        if !extra.is_null() {
            els.insert(2, extra);
        }
        scene(json!(els), json!({ "rays_per_source": 2000 }))
    };
    let r = engine::simulate(&mk(0.25, Value::Null)).unwrap();
    let st = r.detectors[0].stokes;
    assert!(st[2].abs() > 0.9999, "QWP → circular, S3 = {:?}", st);
    let r = engine::simulate(&mk(0.5, Value::Null)).unwrap();
    let st = r.detectors[0].stokes;
    approx(st[0], -1.0, 1e-4, "HWP @45° rotates 0° → 90° (S1 = −1)");
    // Malus: HWP output (90°) through polariser at 60° → cos²(30°)
    let pol = json!({ "id": "p", "name": "p", "position": [100.0, 0.0, 0.0], "kind": "polarizer", "diameter_mm": 25.0,
                      "axis_deg": 60.0, "transmission": 1.0, "extinction_ratio": 1e12 });
    let r = engine::simulate(&mk(0.5, pol)).unwrap();
    approx(r.detectors[0].fraction, (30f64).to_radians().cos().powi(2), 1e-4, "Malus law");
}

#[test]
fn cube_beamsplitter_and_mirror() {
    let s = scene(
        json!([
            laser("L", 0.0, 532.0, 0.5, 0.0, 1.0, json!({"type": "linear", "angle_deg": 0.0})),
            { "id": "bs", "name": "bs", "position": [50.0, 0.0, 0.0], "kind": "beamsplitter_cube", "size_mm": 12.7,
              "material": "N-BK7", "coating": {"type": "ideal", "reflectance": 0.5}, "face_coating": {"type": "ideal", "reflectance": 0.0} },
            detector("T", [100.0, 0.0, 0.0], 0.0, 10.0, 8),
            detector("R", [50.0, 50.0, 0.0], 90.0, 10.0, 8)
        ]),
        json!({ "rays_per_source": 4000 }),
    );
    let r = engine::simulate(&s).unwrap();
    approx(r.detectors[0].fraction, 0.5, 1e-9, "BS transmitted");
    approx(r.detectors[1].fraction, 0.5, 1e-9, "BS reflected toward +Y");

    // 45° silver fold mirror: compare with TMM of a 200 nm Ag film averaged over s/p (unpolarised)
    let s = scene(
        json!([
            laser("L", 0.0, 1064.0, 0.5, 0.0, 1.0, json!({"type": "unpolarized"})),
            { "id": "m", "name": "m", "position": [50.0, 0.0, 0.0], "yaw": -45.0, "kind": "mirror", "diameter_mm": 25.4,
              "thickness_mm": 6.0, "substrate": "N-BK7", "radius_mm": 1e30,
              "coating": {"type": "metal", "metal": "Silver", "thickness_nm": 200.0} },
            detector("D", [50.0, 60.0, 0.0], 90.0, 10.0, 8)
        ]),
        json!({ "rays_per_source": 4000 }),
    );
    let r = engine::simulate(&s).unwrap();
    let ag = find("Silver").unwrap().index(1.064);
    let f = tmm(&[c(1.0, 0.0), ag, c(na("N-BK7", 1064.0), 0.0)], &[0.2], (PI / 4.0).cos(), 1.064);
    approx(r.detectors[0].fraction, 0.5 * (f.big_rs + f.big_rp), 1e-6, "Ag mirror 45° unpolarised");
}

#[test]
fn grating_equation() {
    // 600 l/mm transmission grating at normal incidence: sinθ₁ = λ/Λ
    let s = scene(
        json!([
            laser("L", 0.0, 633.0, 0.3, 0.0, 1.0, json!({"type": "linear", "angle_deg": 0.0})),
            { "id": "g", "name": "g", "position": [50.0, 0.0, 0.0], "kind": "grating", "width_mm": 25.0, "height_mm": 25.0,
              "lines_per_mm": 600.0, "reflective": false, "model": {"type": "table", "orders": [[1, 1.0]]} },
            detector("D", [150.0, 0.0, 0.0], 0.0, 120.0, 400)
        ]),
        json!({ "rays_per_source": 2000 }),
    );
    let r = engine::simulate(&s).unwrap();
    let th = (0.633e-3 * 600.0f64).asin();
    // grating vector = local x, which maps to world +Y at yaw = 0
    approx(r.detectors[0].centroid_mm[0], 100.0 * th.tan(), 0.02, "first-order deflection");
}

#[test]
fn thermal_steady_state() {
    let s = scene(
        json!([
            laser("L", 0.0, 1064.0, 1.0, 0.0, 1.0, json!({"type": "linear", "angle_deg": 0.0})),
            { "id": "dump", "name": "dump", "position": [50.0, 0.0, 0.0], "kind": "beam_dump", "width_mm": 50.0,
              "height_mm": 50.0, "depth_mm": 10.0, "thermal_material": "custom",
              "thermal": { "density": 2700.0, "heat_capacity": 900.0, "conductivity": 200.0, "emissivity": 0.0 },
              "convection_w_m2k": 10.0, "ambient_c": 20.0, "duration_s": 100000.0 }
        ]),
        json!({ "rays_per_source": 1000 }),
    );
    let r = engine::simulate(&s).unwrap();
    let t = &r.thermal[0];
    let area = 2.0 * (0.05 * 0.05 + 2.0 * 0.05 * 0.01);
    approx(t.steady_state_c, 20.0 + 1.0 / (10.0 * area), 1e-6, "T_ss");
    let tau = 2700.0 * 900.0 * 0.05 * 0.05 * 0.01 / (10.0 * area);
    approx(t.time_constant_s, tau, 1e-6, "tau");
    approx(t.end_temp_c, t.steady_state_c - (1.0 / (10.0 * area)) * (-100000.0 / tau).exp(), 1e-3, "transient");
}

#[test]
fn spectra() {
    let bb = Spectrum::Blackbody { temp_k: 3000.0, min_nm: 200.0, max_nm: 5000.0 };
    let (x, p) = bb.tabulate(20001);
    let imax = p.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).unwrap().0;
    approx(x[imax], 2_897_771.955 / 3000.0, 0.5, "Wien peak");
    let g = Spectrum::Gaussian { center_nm: 800.0, fwhm_nm: 10.0 };
    approx(g.coherence_length_mm().unwrap(), (2.0 * 2f64.ln() / PI).sqrt() * 800.0 * 800.0 / 10.0 * 1e-6, 1e-12, "Lc gaussian");
    // numeric Mandel integral for a tabulated Gaussian agrees with the analytic value
    let (xs, ps) = g.tabulate(4001);
    let t = Spectrum::Tabulated { wl_nm: xs, power: ps };
    approx(t.coherence_length_mm().unwrap(), g.coherence_length_mm().unwrap(), 0.01 * g.coherence_length_mm().unwrap(), "Lc numeric");
}
