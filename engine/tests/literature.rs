//! Rebuilds of published setups and handbook values (validation against literature).

use engine::material::{Chi2, Dispersion, Material, find};
use engine::math::{Vec3, c};
use engine::nlo::{InputBeam, Pol, Process, Setup, kz_mode, solve, walkoff};
use std::f64::consts::PI;

const EPS0: f64 = 8.854_187_8128e-12;
const C0: f64 = 299_792_458.0;

fn approx(a: f64, b: f64, tol: f64, what: &str) {
    assert!((a - b).abs() <= tol, "{what}: got {a}, expected {b} ± {tol}");
}

fn axis(theta: f64) -> Vec3 {
    Vec3::new(theta.sin(), 0.0, theta.cos())
}

/// Dispersion-free uniaxial test crystal (n_o = n, n_e = n·(1 + ε)) with d₃₁ = d.
fn ideal_crystal(n: f64, eps: f64, d: f64) -> Material {
    let mut m = find("BBO").unwrap();
    m.name = "ideal".into();
    m.dispersion = Dispersion::Cauchy { a: n, b: 0.0, c: 0.0 };
    m.extraordinary = Some(Dispersion::Cauchy { a: n * (1.0 + eps), b: 0.0, c: 0.0 });
    m.relative_to_air = false;
    m.chi2 = Some(Chi2::C3m { d22: 0.0, d31: d });
    m.absorption = None;
    m.range_um = None;
    m
}

/// Boyd & Kleinman focusing function from the solver: small-signal SHG of a Gaussian beam
/// focused to the crystal centre (θ = 90°: no walk-off, B = 0), normalised so that the
/// near-field limit is h → ξ: h = P₂ / (C P₁² k₁ / (π L)), C = 2ω²d²L²/(n₁²n₂ε₀c³).
fn bk_h(xi: f64, sigma: f64) -> f64 {
    let l = 10.0;
    // 1 mW: conversion ≪ 1e-6, so the undepleted-pump theory applies
    let (n, d, p1, lam) = (1.6, 2.0, 1e-3, 1.064);
    let k1 = 2.0 * PI * n / (lam * 1e-3); // 1/mm
    let b = l / xi; // confocal parameter in the medium
    // Δk = k₂ − 2k₁ = 2σ/b  (B&K: σ = bΔk/2)  →  n_e(2ω) = n + Δk·λ₂/(2π)
    let dk = 2.0 * sigma / b;
    let eps = dk * (lam * 0.5e-3) / (2.0 * PI) / n;
    let m = ideal_crystal(n, eps, d);
    let zr = b / 2.0;
    let st = Setup { mat: &m, axis: axis(PI / 2.0), length_mm: l, d_eff_pm_v: d, process: Process::Shg { type_one: true }, grid: 128, slices: vec![(0.0, 1.0, 1.0)], realizations: 1, seed: 1 };
    let r = solve(&st, &[InputBeam { lam_um: lam, power_w: p1, q: [c(-l / 2.0, -zr), c(-l / 2.0, -zr)], m2: [1.0, 1.0] }]);
    let om = 2.0 * PI * C0 / (lam * 1e-6);
    let cc = 2.0 * om * om * (d * 1e-12f64).powi(2) * (l * 1e-3f64).powi(2) / (n * n * n * EPS0 * C0.powi(3));
    r.p_out_peak_w / (cc * p1 * p1 * k1 / (PI * l) * 1e6) // k₁/L in 1/mm² → 1/m²
}

/// max over σ of h(ξ, σ) by golden-section search on σ ∈ [0, 1.5]; returns (h_m, σ_m).
fn bk_hm(xi: f64) -> (f64, f64) {
    let (mut a, mut b) = (0.0, 1.5);
    let g = 0.5 * (5f64.sqrt() - 1.0);
    for _ in 0..18 {
        let (x1, x2) = (b - g * (b - a), a + g * (b - a));
        if bk_h(xi, x1) > bk_h(xi, x2) { b = x2 } else { a = x1 }
    }
    let s = 0.5 * (a + b);
    (bk_h(xi, s), s)
}

#[test]
fn boyd_kleinman_optimum_focusing() {
    // Phase-matched (σ = 0) closed form of the B&K integral: h = arctan²(ξ)/ξ.
    for xi in [0.1f64, 1.0, 2.84, 5.0] {
        let exact = xi.atan().powi(2) / xi;
        approx(bk_h(xi, 0.0), exact, 1e-3 * exact, &format!("h(ξ = {xi}, σ = 0)"));
    }
    // Boyd & Kleinman, J. Appl. Phys. 39, 3597 (1968): optimum h_m(B = 0) = 1.068 at ξ = 2.84.
    let (hm, sm) = bk_hm(2.84);
    approx(hm, 1.068, 0.003, "h_m at ξ = 2.84");
    // optimum mismatch σ_m and off-optimum h_m from direct quadrature of the B&K integral
    approx(sm, 0.573, 0.01, "σ_m at ξ = 2.84");
    approx(bk_hm(1.0).0, 0.776, 0.003, "h_m at ξ = 1");
    approx(bk_hm(5.0).0, 0.979, 0.003, "h_m at ξ = 5");
}

#[test]
fn kdp_shg_handbook_values() {
    // EKSMA KDP/DKDP datasheet (rev. 2022-05-10), SHG of 1064 nm: type I θ = 41.2°,
    // walk-off 28 mrad; type II θ = 59.1°, walk-off 25 mrad.
    let kdp = find("KDP").unwrap();
    let pm = engine::nlo::phase_match(&kdp, "shg_i", 1.064, 1.064, 45.0);
    approx(pm[0].theta_deg, 41.2, 0.15, "KDP type I θ");
    approx(pm[0].walkoff_mrad, 28.0, 1.5, "KDP type I walk-off (mrad)");
    let pm2 = engine::nlo::phase_match(&kdp, "shg_ii", 1.064, 1.064, 0.0);
    approx(pm2[0].theta_deg, 59.1, 0.3, "KDP type II θ");
    approx(pm2[0].walkoff_mrad, 25.0, 1.5, "KDP type II walk-off (mrad)");
}

#[test]
fn bbo_shg_handbook_values() {
    // EKSMA BBO: type I 1064 nm SHG walk-off 55.9 mrad (3.20°) at θ = 22.8°.
    let bbo = find("BBO").unwrap();
    let pm = engine::nlo::phase_match(&bbo, "shg_i", 1.064, 1.064, 90.0);
    approx(pm[0].theta_deg, 22.8, 0.1, "BBO type I θ");
    approx(pm[0].walkoff_mrad, 55.9, 1.5, "BBO type I walk-off (mrad)");
}



/// sinc²(ΔkL/2) FWHM acceptance for L = 10 mm from dΔk/dx (|Δk|L/2 = 1.3916 at half maximum).
fn fwhm_per_cm(d_dk: f64) -> f64 {
    4.0 * 1.3916 / (10.0 * d_dk.abs())
}

#[test]
fn kdp_acceptance_bandwidths() {
    // EKSMA KDP/DKDP datasheet (rev. 2022-05-10), SHG of 1064 nm, FWHM for 1 cm:
    // type I Δθ = 1.1 mrad, Δλ = 21 nm; type II Δθ = 2.2 mrad.
    // (The same table gives type II Δλ = 4.5 nm, which Zernike's Sellmeier does not reproduce:
    // it gives ≈ 20 nm·cm — see README → Validation.)
    let kdp = find("KDP").unwrap();
    for (ty, dth_lit, dl_lit) in [("shg_i", 1.1, Some(21.0)), ("shg_ii", 2.2, None)] {
        let th = engine::nlo::phase_match(&kdp, ty, 1.064, 1.064, 45.0)[0].theta_deg.to_radians();
        let dk = |t: f64, lam: f64| -> f64 {
            let a = axis(t);
            let kz = |p: Pol, l: f64| kz_mode(&kdp, p, l, a, 0.0, 0.0).unwrap();
            if ty == "shg_i" { 2.0 * kz(Pol::O, lam) - kz(Pol::E, lam / 2.0) } else { kz(Pol::O, lam) + kz(Pol::E, lam) - kz(Pol::E, lam / 2.0) }
        };
        let h = 1e-6;
        let dth = (dk(th + h, 1.064) - dk(th - h, 1.064)) / (2.0 * h); // 1/mm per rad
        approx(fwhm_per_cm(dth) * 1e3, dth_lit, 0.1 * dth_lit, &format!("KDP {ty} Δθ·L (mrad·cm)"));
        if let Some(dl_lit) = dl_lit {
            let dl = (dk(th, 1.064 + h) - dk(th, 1.064 - h)) / (2.0 * h) * 1e-3; // 1/mm per nm
            approx(fwhm_per_cm(dl), dl_lit, 0.1 * dl_lit, &format!("KDP {ty} Δλ·L (nm·cm)"));
        }
    }
}

#[test]
fn calcite_displacer_walk_off() {
    // New Light Photonics beam-displacer table (calcite, optic axis at 45°): ρ = 6.18° at
    // 632.8 nm, 5.93° at 1064 nm, 5.73° at 1550 nm (Ghosh 1999 dispersion gives the same).
    let ca = find("Calcite").unwrap();
    for (lam, lit) in [(0.6328, 6.18), (1.064, 5.93), (1.55, 5.73)] {
        approx(walkoff(&ca, lam, axis(45f64.to_radians())).to_degrees(), lit, 0.03, &format!("calcite walk-off at {lam} µm (deg)"));
    }
}

#[test]
fn quartz_waveplate_birefringence() {
    // Ghosh, Opt. Commun. 163, 95 (1999): Δn = n_e − n_o = 0.00904 at 632.8 nm and 0.00874 at
    // 1064 nm → true zero-order λ/2 plates 35.0 µm and 60.9 µm thick.
    let q = find("Crystal Quartz").unwrap();
    for (lam, dn, t_half_um) in [(0.6328, 0.00904, 35.0), (1.064, 0.00874, 60.9)] {
        let d = q.index_e(lam).unwrap().re - q.index(lam).re;
        approx(d, dn, 2e-5, &format!("quartz Δn at {lam} µm"));
        approx(lam / (2.0 * d), t_half_um, 0.2, &format!("λ/2 thickness at {lam} µm (µm)"));
    }
}

#[test]
fn fresnel_rhomb_total_internal_reflection_phase() {
    // Fresnel's rhomb (n = 1.51): 45° retardance per total internal reflection at 48°37′ or
    // 54°37′ (Born & Wolf, Principles of Optics, §1.5.4); maximum 45.9° at 51.3°.
    let delta = |th_deg: f64| {
        let f = engine::thinfilm::fresnel(c(1.51, 0.0), c(1.0, 0.0), th_deg.to_radians().cos(), 0.6);
        assert!((f.big_rs - 1.0).abs() < 1e-12 && (f.big_rp - 1.0).abs() < 1e-12, "total reflection");
        (f.rs.arg() - f.rp.arg()).to_degrees()
    };
    approx(delta(48.0 + 37.0 / 60.0), 45.0, 0.02, "retardance at 48°37′");
    approx(delta(54.0 + 37.0 / 60.0), 45.0, 0.02, "retardance at 54°37′");
    approx(delta(51.34), 45.94, 0.02, "maximum retardance");
}

#[test]
fn airy_pattern_of_a_circular_aperture() {
    // Airy (1835); Born & Wolf §8.5.2: uniformly illuminated circular aperture of diameter D,
    // focused by a lens of focal length f: first dark ring at r = 1.22 λf/D, 83.8 % of the
    // power inside it. End-to-end: ray trace, aperture mask, lens mapping, wave propagation.
    let (wl, w0, dap, r1, ct, lens_x) = (632.8f64, 40.0, 5.0, 51.5, 4.0, 100.0);
    let ng = find("N-BK7").unwrap().index(wl * 1e-3).re;
    let f = r1 / (ng - 1.0);
    let bfl = f - ct / ng; // collimated input, curved side first
    let focus_x = lens_x + ct / 2.0 + bfl;
    let (size, npx) = (0.12, 241);
    let els = serde_json::json!([
        { "id": "L", "name": "L", "position": [0.0, 0.0, 0.0], "kind": "laser_source", "power_w": 1.0, "spectrum": { "kind": "monochromatic", "wl_nm": wl },
          "waist_mm": [w0, w0], "waist_z_mm": [0.0, 0.0], "m2": [1.0, 1.0], "polarization": {"type": "linear", "angle_deg": 0.0} },
        { "id": "A", "name": "A", "position": [lens_x - 5.0, 0.0, 0.0], "kind": "aperture", "outer_mm": 100.0, "hole": {"type": "circle", "diameter_mm": dap} },
        { "id": "lens", "name": "lens", "position": [lens_x, 0.0, 0.0], "kind": "lens", "diameter_mm": 25.4, "center_thickness_mm": ct, "material": "N-BK7",
          "r1_mm": r1, "r2_mm": 1e30, "coating1": {"type": "ideal", "reflectance": 0.0}, "coating2": {"type": "ideal", "reflectance": 0.0} },
        { "id": "D", "name": "D", "position": [focus_x, 0.0, 0.0], "kind": "detector", "width_mm": size, "height_mm": size, "nx": npx, "ny": npx }
    ]);
    let s: engine::scene::Scene = serde_json::from_value(serde_json::json!({ "ambient": "Vacuum", "elements": els, "settings": { "rays_per_source": 2000, "wave": { "grid": 512 } } })).unwrap();
    let r = engine::simulate(&s).unwrap();
    let d = r.wave.detectors.iter().find(|d| d.id == "D").unwrap_or_else(|| panic!("{:?}", r.warnings));
    let px = size / npx as f64;
    // azimuthally averaged profile (bins of one pixel)
    let nb = npx / 2;
    let (mut sum, mut cnt) = (vec![0.0f64; nb], vec![0.0f64; nb]);
    let mut inside = vec![0.0f64; nb]; // power with r < (k+1)·px
    for iy in 0..npx {
        for ix in 0..npx {
            let (x, y) = ((ix as f64 + 0.5 - npx as f64 / 2.0) * px, (iy as f64 + 0.5 - npx as f64 / 2.0) * px);
            let rr = x.hypot(y);
            let k = (rr / px) as usize;
            let irr = d.irradiance[iy * npx + ix];
            if k < nb {
                sum[k] += irr;
                cnt[k] += 1.0;
            }
            for (j, v) in inside.iter_mut().enumerate() {
                if rr < (j as f64 + 1.0) * px {
                    *v += irr * px * px;
                }
            }
        }
    }
    let prof: Vec<f64> = sum.iter().zip(&cnt).map(|(s, c)| s / c.max(1.0)).collect();
    let r0 = 1.22 * wl * 1e-6 * f / dap; // 15.4 µm
    let k0 = (r0 / px) as usize;
    let kmin = (k0 - 6..k0 + 6).min_by(|a, b| prof[*a].total_cmp(&prof[*b])).unwrap();
    approx((kmin as f64 + 0.5) * px, r0, 0.02 * r0, "first dark ring radius (mm)");
    assert!(prof[kmin] < 0.01 * prof[0], "dark ring depth {} vs centre {}", prof[kmin], prof[0]);
    // encircled energy at the first zero, relative to the power through the aperture
    let p_ap = 1.0 - (-2.0 * (dap / 2.0f64).powi(2) / (w0 * w0)).exp();
    let ee = inside[(r0 / px).round() as usize - 1] / p_ap;
    approx(ee, 0.838, 0.01, "encircled energy inside the first dark ring");
}

