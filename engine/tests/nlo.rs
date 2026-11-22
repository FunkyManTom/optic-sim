//! Frequency-conversion solver against analytic nonlinear-optics results.

use engine::material::find;
use engine::math::{Vec3, c};
use engine::nlo::{InputBeam, Pol, Process, Setup, kz_mode, n_mode, solve, walkoff};
use std::f64::consts::PI;

const EPS0: f64 = 8.854_187_8128e-12;
const C0: f64 = 299_792_458.0;

fn approx(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: got {a}, expected {b} ± {tol}");
}

fn axis(theta: f64) -> Vec3 {
    Vec3::new(theta.sin(), 0.0, theta.cos())
}

/// Phase-matching angle (rad) for type-I SHG by bisection on Δk = 2k_o(ω) − k_e(2ω, θ).
fn pm_angle(mat: &engine::material::Material, lam: f64) -> f64 {
    let dk = |t: f64| 2.0 * kz_mode(mat, Pol::O, lam, axis(t), 0.0, 0.0).unwrap() - kz_mode(mat, Pol::E, lam / 2.0, axis(t), 0.0, 0.0).unwrap();
    let (mut lo, mut hi) = (0.01, 1.5);
    for _ in 0..100 {
        let m = 0.5 * (lo + hi);
        if dk(lo) * dk(m) <= 0.0 { hi = m } else { lo = m }
    }
    0.5 * (lo + hi)
}

/// Collimated Gaussian at its waist inside the crystal: q = −i z_R (medium units).
fn beam(lam: f64, w: f64, p: f64, n: f64) -> InputBeam {
    let zr = PI * w * w / (lam * 1e-3 / n);
    InputBeam { lam_um: lam, power_w: p, q: [c(0.0, -zr), c(0.0, -zr)], m2: [1.0, 1.0] }
}

fn setup(mat: &engine::material::Material, theta: f64, l: f64, d: f64) -> Setup<'_> {
    Setup { mat, axis: axis(theta), length_mm: l, d_eff_pm_v: d, process: Process::Shg { type_one: true }, grid: 128, slices: vec![(0.0, 1.0, 1.0)], realizations: 1, seed: 1 }
}

#[test]
fn bbo_phase_matching_angle() {
    let bbo = find("BBO").unwrap();
    approx(pm_angle(&bbo, 1.064).to_degrees(), 22.8, 0.1, "BBO type I 1064 nm");
    approx(pm_angle(&bbo, 0.532).to_degrees(), 47.6, 0.15, "BBO type I 532 nm");
    let kdp = find("KDP").unwrap();
    approx(pm_angle(&kdp, 1.064).to_degrees(), 41.2, 0.1, "KDP type I 1064 nm");
    // BBO walk-off at 532 nm, θ = 22.8°: ≈ 56 mrad (3.2°)
    approx(walkoff(&bbo, 0.532, axis(pm_angle(&bbo, 1.064))) * 1e3, 56.0, 3.0, "walk-off (mrad)");
}

#[test]
fn small_signal_shg_matches_analytic_and_sinc_zero() {
    let bbo = find("BBO").unwrap();
    let th = pm_angle(&bbo, 1.064);
    let (l, w, p, d) = (1.0, 0.5, 2.0e4, 2.0);
    let n1 = n_mode(&bbo, Pol::O, 1.064, axis(th));
    let n2 = n_mode(&bbo, Pol::E, 0.532, axis(th));
    let r = solve(&setup(&bbo, th, l, d), &[beam(1.064, w, p, n1)]);
    let om = 2.0 * PI * C0 / 1.064e-6;
    let cc = 2.0 * om * om * (d * 1e-12f64).powi(2) * (l * 1e-3f64).powi(2) / (n1 * n1 * n2 * EPS0 * C0.powi(3));
    let expected = cc * p * p / (PI * (w * 1e-3f64).powi(2));
    approx(r.p_out_peak_w, expected, 0.02 * expected, "small-signal SHG power (collimated Gaussian)");
    approx(r.delta_k_per_mm, 0.0, 1e-6, "phase matched");
    // detune so that Δk L = 2π → first zero of sinc²(ΔkL/2)
    let dkdth = {
        let h = 1e-6;
        let dk = |t: f64| 2.0 * kz_mode(&bbo, Pol::O, 1.064, axis(t), 0.0, 0.0).unwrap() - kz_mode(&bbo, Pol::E, 0.532, axis(t), 0.0, 0.0).unwrap();
        (dk(th + h) - dk(th - h)) / (2.0 * h)
    };
    let r0 = solve(&setup(&bbo, th + 2.0 * PI / l / dkdth, l, d), &[beam(1.064, w, p, n1)]);
    assert!(r0.p_out_peak_w < 0.02 * expected, "sinc² zero: {} vs {}", r0.p_out_peak_w, expected);
}

#[test]
fn pump_depletion_follows_tanh_squared_and_conserves_energy() {
    let bbo = find("BBO").unwrap();
    let th = pm_angle(&bbo, 1.064);
    let (l, w, d) = (1.0, 2.0, 2.0);
    let n1 = n_mode(&bbo, Pol::O, 1.064, axis(th));
    let n2 = n_mode(&bbo, Pol::E, 0.532, axis(th));
    let om = 2.0 * PI * C0 / 1.064e-6;
    let cc = 2.0 * om * om * (d * 1e-12f64).powi(2) * (l * 1e-3f64).powi(2) / (n1 * n1 * n2 * EPS0 * C0.powi(3));
    // choose the centre intensity so that the small-signal local efficiency C·I = 1
    let i_c = 1.0 / cc;
    let p = i_c * PI * (w * 1e-3f64).powi(2) / 2.0;
    let r = solve(&setup(&bbo, th, l, d), &[beam(1.064, w, p, n1)]);
    let nn = r.grid;
    let centre = r.depletion_map[(nn / 2) * nn + nn / 2];
    // plane-wave phase-matched SHG with n₁ = n₂: η = tanh²(√(C I))
    approx(1.0 - centre, 1f64.tanh().powi(2), 0.01, "local conversion at the beam centre");
    approx(r.transmitted_fraction[0] * p + r.p_out_peak_w, p, 0.005 * p, "energy conservation (Manley–Rowe)");
}

#[test]
fn harmonic_beam_walk_off_and_quality() {
    let bbo = find("BBO").unwrap();
    let th = pm_angle(&bbo, 1.064);
    let (l, w) = (4.0, 0.6);
    let n1 = n_mode(&bbo, Pol::O, 1.064, axis(th));
    let r = solve(&setup(&bbo, th, l, 2.0), &[beam(1.064, w, 1e3, n1)]);
    let rho = walkoff(&bbo, 0.532, axis(th));
    // generated uniformly along L and walking off at ρ: mean lateral offset L·tanρ/2
    approx(r.centroid_mm[0].abs(), l * rho.tan() / 2.0, 0.1 * l * rho.tan() / 2.0, "walk-off centroid");
    // y (no walk-off): harmonic of a collimated Gaussian has w₀ = w/√2 and M² = 1
    approx(r.w0_mm[1], w / 2f64.sqrt(), 0.02 * w, "harmonic waist (no walk-off axis)");
    approx(r.m2[1], 1.0, 0.05, "harmonic M² (no walk-off axis)");
}

#[test]
fn phase_match_scan_bbo() {
    let bbo = engine::material::catalog().into_iter().find(|m| m.name == "BBO").unwrap();
    let r = engine::nlo::phase_match(&bbo, "shg_i", 1.064, 0.0, 90.0);
    assert_eq!(r.len(), 1, "{r:?}");
    approx(r[0].theta_deg, 22.8, 0.2, "BBO type I SHG 1064");
    let t = engine::nlo::phase_match(&bbo, "sfg_ii", 1.064, 0.532, 90.0);
    assert!(t.iter().any(|p| (p.theta_deg - 38.6).abs() < 0.3 && p.config.starts_with("e(1064")), "{t:?}");
}
