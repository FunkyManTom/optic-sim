//! Second-order frequency conversion (SHG, SFG — type I and II) in uniaxial crystals.
//!
//! Split-step solution of the coupled-amplitude equations in SI units with
//! E(r,t) = A e^{i(kz−ωt)} + c.c. and I = 2 n ε₀ c |A|² (R. W. Boyd, *Nonlinear Optics*,
//! 3rd ed., eqs. 2.2.10–2.2.12 for SFG and 2.7.10–2.7.11 for SHG):
//!   SFG: dA₁/dz = i(2ω₁d/n₁c) A₃A₂* e^{−iΔkz},  dA₂/dz = i(2ω₂d/n₂c) A₃A₁* e^{−iΔkz},
//!        dA₃/dz = i(2ω₃d/n₃c) A₁A₂ e^{iΔkz},     Δk = k₁ + k₂ − k₃
//!   SHG: dA₁/dz = i(2ω₁d/n₁c) A₂A₁* e^{−iΔkz},  dA₂/dz = i(ω₂d/n₂c) A₁² e^{iΔkz},  Δk = 2k₁ − k₂
//! Each field is propagated between nonlinear sub-steps in the angular-spectrum domain with
//! the exact dispersion relation of its polarisation (o: k_z = √(n_o²k₀² − k_x² − k_y²);
//! e: root of (k·ĉ)²/n_e² + (|k|² − (k·ĉ)²)/n_o² = k₀²), relative to its on-axis k_z. This
//! yields phase matching, angular and walk-off effects and diffraction self-consistently.
//! Pulses are treated quasi-statically by time slices (group-velocity mismatch is only
//! checked, not modelled); M² > 1 by an ensemble of tilted coherent Gaussians.

use crate::material::Material;
use crate::math::{C64, Rng, Vec3, c};
use rustfft::{Fft, FftPlanner};
use serde::Serialize;
use std::f64::consts::PI;
use std::sync::Arc;

const EPS0: f64 = 8.854_187_8128e-12;
const C0: f64 = 299_792_458.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pol {
    O,
    E,
}

#[derive(Clone, Debug)]
pub struct InputBeam {
    pub lam_um: f64,
    /// Peak power in the polarisation component used by the process (W).
    pub power_w: f64,
    /// Complex beam parameter per axis inside the crystal at the entry face, q = z − i z_R
    /// (mm, medium units: field ∝ exp(i n k₀ x² / 2q)).
    pub q: [C64; 2],
    pub m2: [f64; 2],
}

#[derive(Clone, Copy, Debug)]
pub enum Process {
    /// Second-harmonic generation; `type_one` = both photons in the same polarisation.
    Shg { type_one: bool },
    /// Sum-frequency generation of two beams.
    Sfg { type_one: bool },
}

#[derive(Clone, Debug, Serialize, Default)]
pub struct NloResult {
    pub lam_out_um: f64,
    /// Peak output power for a single slice / energy-weighted mean for pulses (W).
    pub p_out_peak_w: f64,
    /// Energy conversion efficiency relative to the total input energy in the process.
    pub efficiency: f64,
    pub delta_k_per_mm: f64,
    pub theta_deg: f64,
    pub d_eff_pm_v: f64,
    pub walkoff_mrad: f64,
    /// FWHM spectral acceptance of the crystal for the first input (nm).
    pub acceptance_nm: f64,
    /// Output beam: 1/e² waist radius, waist position relative to the exit face (in air,
    /// + = downstream), M², centroid offset (mm) and mean slope (rad) at the exit face, per axis.
    pub w0_mm: [f64; 2],
    pub waist_z_mm: [f64; 2],
    pub m2: [f64; 2],
    pub centroid_mm: [f64; 2],
    pub slope_rad: [f64; 2],
    /// Output pulse FWHM (s) when pulsed.
    pub pulse_out_s: Option<f64>,
    /// Remaining fraction of each input's power (depletion), mean over the beam.
    pub transmitted_fraction: Vec<f64>,
    /// Local transmitted fraction of input 1 on the entry-face grid (row-major, `grid`²),
    /// spacing `grid_d_mm`, centred on the chief ray.
    pub depletion_map: Vec<f64>,
    pub grid: usize,
    pub grid_d_mm: f64,
    pub notes: Vec<String>,
}

/// k_z(kx, ky) (1/mm) for a polarisation mode in a uniaxial crystal with optic axis ĉ.
pub fn kz_mode(mat: &Material, pol: Pol, lam_um: f64, axis: Vec3, kx: f64, ky: f64) -> Option<f64> {
    let k0 = 2.0 * PI / (lam_um * 1e-3);
    let no = mat.index(lam_um).re;
    match pol {
        Pol::O => {
            let s = (no * k0).powi(2) - kx * kx - ky * ky;
            if s > 0.0 { Some(s.sqrt()) } else { None }
        }
        Pol::E => {
            let ne = mat.index_e(lam_um)?.re;
            // index ellipsoid: 1/n²(θ) = cos²θ/n_o² + sin²θ/n_e², cos θ = k̂·ĉ
            let a = 1.0 / (no * no) - 1.0 / (ne * ne);
            let b = 1.0 / (ne * ne);
            let t = kx * axis.x + ky * axis.y;
            let qa = a * axis.z * axis.z + b;
            let qb = 2.0 * a * axis.z * t;
            let qc = a * t * t + b * (kx * kx + ky * ky) - k0 * k0;
            let disc = qb * qb - 4.0 * qa * qc;
            if disc < 0.0 {
                return None;
            }
            Some((-qb + disc.sqrt()) / (2.0 * qa))
        }
    }
}

/// Effective (phase) index of a mode propagating along +z.
pub fn n_mode(mat: &Material, pol: Pol, lam_um: f64, axis: Vec3) -> f64 {
    kz_mode(mat, pol, lam_um, axis, 0.0, 0.0).unwrap_or(0.0) / (2.0 * PI / (lam_um * 1e-3))
}

/// Walk-off angle (rad) of the e-wave travelling along +z (ray vs wave vector).
pub fn walkoff(mat: &Material, lam_um: f64, axis: Vec3) -> f64 {
    let k0 = 2.0 * PI / (lam_um * 1e-3);
    let h = 1e-6 * k0;
    let f = |kx: f64| kz_mode(mat, Pol::E, lam_um, axis, kx, 0.0).unwrap_or(0.0);
    let g = |ky: f64| kz_mode(mat, Pol::E, lam_um, axis, 0.0, ky).unwrap_or(0.0);
    let dx = (f(h) - f(-h)) / (2.0 * h);
    let dy = (g(h) - g(-h)) / (2.0 * h);
    (dx * dx + dy * dy).sqrt().atan()
}

fn polarisations(mat: &Material, process: Process) -> (Pol, Pol, Pol) {
    let negative = mat.index_e(1.0).map(|ne| ne.re < mat.index(1.0).re).unwrap_or(true);
    let one = matches!(process, Process::Shg { type_one: true } | Process::Sfg { type_one: true });
    match (negative, one) {
        (true, true) => (Pol::O, Pol::O, Pol::E),
        (true, false) => (Pol::O, Pol::E, Pol::E),
        (false, true) => (Pol::E, Pol::E, Pol::O),
        (false, false) => (Pol::O, Pol::E, Pol::O),
    }
}

/// Centred 2-D FFT of an n×n array.
fn fft2(f: &Arc<dyn Fft<f64>>, a: &mut [C64], n: usize) {
    let mut tmp = vec![c(0.0, 0.0); n];
    for r in 0..n {
        let row = &mut a[r * n..(r + 1) * n];
        for (i, z) in row.iter_mut().enumerate() {
            if i % 2 == 1 {
                *z = -*z;
            }
        }
        f.process(row);
        for (i, z) in row.iter_mut().enumerate() {
            if i % 2 == 1 {
                *z = -*z;
            }
        }
    }
    for col in 0..n {
        for r in 0..n {
            tmp[r] = a[r * n + col] * if r % 2 == 1 { -1.0 } else { 1.0 };
        }
        f.process(&mut tmp);
        for r in 0..n {
            a[r * n + col] = tmp[r] * if r % 2 == 1 { -1.0 } else { 1.0 };
        }
    }
}

pub struct Setup<'a> {
    pub mat: &'a Material,
    /// optic axis in the beam frame (z = propagation direction)
    pub axis: Vec3,
    pub length_mm: f64,
    pub d_eff_pm_v: f64,
    pub process: Process,
    pub grid: usize,
    /// temporal slices (time s, relative power, quadrature weight); CW: [(0, 1, 1)]
    pub slices: Vec<(f64, f64, f64)>,
    pub realizations: usize,
    pub seed: u64,
}

/// Run the conversion for one (pair of) input beam(s).
pub fn solve(st: &Setup, beams: &[InputBeam]) -> NloResult {
    let mut res = NloResult::default();
    let (p1, p2, p3) = polarisations(st.mat, st.process);
    let shg = matches!(st.process, Process::Shg { .. });
    let shg_type1 = matches!(st.process, Process::Shg { type_one: true });
    let b1 = &beams[0];
    let b2 = if shg { &beams[0] } else { &beams[1] };
    let lam3 = 1.0 / (1.0 / b1.lam_um + 1.0 / b2.lam_um);
    res.lam_out_um = lam3;
    let ax = st.axis.normalize();
    res.theta_deg = ax.z.abs().min(1.0).acos().to_degrees();
    res.d_eff_pm_v = st.d_eff_pm_v;
    let k0 = |l: f64| 2.0 * PI / (l * 1e-3);
    let kz1 = kz_mode(st.mat, p1, b1.lam_um, ax, 0.0, 0.0).unwrap_or(0.0);
    let kz2 = kz_mode(st.mat, p2, b2.lam_um, ax, 0.0, 0.0).unwrap_or(0.0);
    let kz3 = kz_mode(st.mat, p3, lam3, ax, 0.0, 0.0).unwrap_or(0.0);
    let dk = kz1 + kz2 - kz3; // 1/mm
    res.delta_k_per_mm = dk;
    res.walkoff_mrad = [(p1, b1.lam_um), (p2, b2.lam_um), (p3, lam3)].iter().filter(|x| x.0 == Pol::E).map(|x| walkoff(st.mat, x.1, ax)).fold(0.0, f64::max) * 1e3;
    // spectral acceptance (FWHM of sinc², |Δk|L/2 = 1.392) w.r.t. input-1 wavelength
    {
        let h = 1e-4;
        let dk_at = |l: f64| {
            let l2 = if shg { l } else { b2.lam_um };
            let l3 = 1.0 / (1.0 / l + 1.0 / l2);
            kz_mode(st.mat, p1, l, ax, 0.0, 0.0).unwrap_or(0.0) + kz_mode(st.mat, p2, l2, ax, 0.0, 0.0).unwrap_or(0.0) - kz_mode(st.mat, p3, l3, ax, 0.0, 0.0).unwrap_or(0.0)
        };
        let deriv = (dk_at(b1.lam_um + h) - dk_at(b1.lam_um - h)) / (2.0 * h); // 1/mm per µm
        res.acceptance_nm = if deriv.abs() > 0.0 { 2.0 * 2.0 * 1.3916 / (st.length_mm * deriv.abs()) * 1e3 } else { f64::INFINITY };
    }

    // ---- grid ----
    let n = st.grid.clamp(32, 1024).next_power_of_two();
    let l = st.length_mm;
    let beam_w = |b: &InputBeam, a: usize, z: f64| {
        let q = b.q[a] + z;
        // w² = −λ_m / (π Im(1/q)) ; Im(1/q) = zR / |q|²
        let lam_m = b.lam_um * 1e-3 / st.mat.index(b.lam_um).re;
        (lam_m * q.norm_sqr() / (PI * q.im.abs().max(1e-30))).sqrt() * b.m2[a].sqrt()
    };
    let mut wmax: f64 = 0.0;
    for b in [b1, b2] {
        for a in 0..2 {
            wmax = wmax.max(beam_w(b, a, 0.0)).max(beam_w(b, a, l));
        }
    }
    let shift = l * (res.walkoff_mrad * 1e-3).tan();
    let extent = 2.0 * (3.2 * wmax + shift);
    let d = extent / n as f64;
    res.grid = n;
    res.grid_d_mm = d;
    // longitudinal steps: phase mismatch and diffraction resolved
    let nz = ((l * dk.abs() / 0.15).ceil() as usize).clamp(60, 4000);
    let dz = l / nz as f64;
    let mut planner = FftPlanner::<f64>::new();
    let fwd = planner.plan_fft_forward(n);
    let inv = planner.plan_fft_inverse(n);
    let df = 1.0 / (n as f64 * d); // cycles/mm
    let make_prop = |pol: Pol, lam: f64, kz0: f64| -> Vec<C64> {
        let mut p = vec![c(0.0, 0.0); n * n];
        for iy in 0..n {
            let ky = 2.0 * PI * (iy as f64 - (n / 2) as f64) * df;
            for ix in 0..n {
                let kx = 2.0 * PI * (ix as f64 - (n / 2) as f64) * df;
                p[iy * n + ix] = match kz_mode(st.mat, pol, lam, ax, kx, ky) {
                    Some(kz) => c(0.0, (kz - kz0) * dz).exp(),
                    None => c(0.0, 0.0),
                };
            }
        }
        p
    };
    let prop1 = make_prop(p1, b1.lam_um, kz1);
    let prop2 = if shg && shg_type1 { vec![] } else { make_prop(p2, b2.lam_um, kz2) };
    let prop3 = make_prop(p3, lam3, kz3);
    let half = |p: &Vec<C64>| -> Vec<C64> { p.iter().map(|z| z.sqrt()).collect() };
    let (h1, h2, h3) = (half(&prop1), if prop2.is_empty() { vec![] } else { half(&prop2) }, half(&prop3));
    let deff = st.d_eff_pm_v * 1e-12;

    let n1 = n_mode(st.mat, p1, b1.lam_um, ax);
    let n2 = n_mode(st.mat, p2, b2.lam_um, ax);
    let n3 = n_mode(st.mat, p3, lam3, ax);
    let om = |lam: f64| 2.0 * PI * C0 / (lam * 1e-6);
    let (w1, w2, w3) = (om(b1.lam_um), om(b2.lam_um), om(lam3));
    // coupling coefficients (1/m per V/m)
    let g1 = 2.0 * w1 * deff / (n1 * C0);
    let g2 = 2.0 * w2 * deff / (n2 * C0);
    let g3 = if shg && shg_type1 { w3 * deff / (n3 * C0) } else { 2.0 * w3 * deff / (n3 * C0) };
    let dz_m = dz * 1e-3;
    let dk_m = dk * 1e3;
    let da_m2 = (d * 1e-3).powi(2);
    let power = |a: &[C64], nn: f64| a.iter().map(|z| z.norm_sqr()).sum::<f64>() * 2.0 * nn * EPS0 * C0 * da_m2;

    let mut rng = Rng::new(st.seed, 0xC0FFEE);
    let partial = b1.m2.iter().chain(b2.m2.iter()).any(|m| *m > 1.02);
    let nreal = if partial { st.realizations.max(2) } else { 1 };
    // accumulators (energy-weighted)
    let (mut e_in, mut e_out) = (0.0, 0.0);
    let mut e_in_each = [0.0, 0.0];
    let mut e_left = [0.0, 0.0];
    let mut dep_num = vec![0.0; n * n];
    let mut dep_den = vec![0.0; n * n];
    let mut mom = [[0.0f64; 6]; 2]; // per axis: Σw, Σx, Σx², Σu, Σu², Σxu  (u = reduced slope)
    let mut t_mom = (0.0, 0.0, 0.0); // Σ P3 w, Σ P3 w t, Σ P3 w t²
    let mut slice_out = vec![0.0; st.slices.len()];
    let k3 = k0(lam3) * n3; // 1/mm

    let init = |b: &InputBeam, nn: f64, power: f64, tilt: [f64; 2]| -> Vec<C64> {
        let k = k0(b.lam_um) * nn;
        // coherent member of a Gaussian–Schell ensemble: same waist (intensity) and waist
        // position, Rayleigh range M²·z_R; the random tilts supply the extra divergence
        let qc = [c(b.q[0].re, b.q[0].im * b.m2[0]), c(b.q[1].re, b.q[1].im * b.m2[1])];
        let mut a = vec![c(0.0, 0.0); n * n];
        for iy in 0..n {
            for ix in 0..n {
                let x = (ix as f64 - (n / 2) as f64) * d;
                let y = (iy as f64 - (n / 2) as f64) * d;
                let ph = c(0.0, k / 2.0) * (x * x / qc[0] + y * y / qc[1]) + c(0.0, k * (tilt[0] * x + tilt[1] * y));
                a[iy * n + ix] = ph.exp();
            }
        }
        let p = a.iter().map(|z| z.norm_sqr()).sum::<f64>() * 2.0 * nn * EPS0 * C0 * da_m2;
        let s = (power / p.max(1e-300)).sqrt();
        a.iter_mut().for_each(|z| *z *= s);
        a
    };
    let tilt_of = |b: &InputBeam, rng: &mut Rng, nn: f64| -> [f64; 2] {
        let mut t = [0.0; 2];
        for a in 0..2 {
            if b.m2[a] > 1.02 {
                // GSM ensemble (see wave.rs): σ_α = λ/(2π σ_g), σ_g = w₀/√((M²)²−1)
                let lam_m = b.lam_um * 1e-3 / nn;
                let zr = b.q[a].im.abs();
                let w0 = (zr * lam_m / PI).sqrt() * b.m2[a].sqrt();
                let sg = w0 / (b.m2[a].powi(2) - 1.0).sqrt();
                t[a] = rng.normal() * lam_m / (2.0 * PI * sg);
            }
        }
        t
    };

    // Independent (realisation, pulse slice) jobs run in parallel; their sums are folded in a
    // fixed order afterwards, so results do not depend on the thread count.
    struct Job {
        si: usize,
        tt: f64,
        w: f64,
        pin: [f64; 2],
        pout: f64,
        left: [f64; 2],
        dep_num: Vec<f64>,
        dep_den: Vec<f64>,
        mom: [[f64; 6]; 2],
    }
    let tilts: Vec<([f64; 2], [f64; 2])> = (0..nreal)
        .map(|_| {
            let t1 = tilt_of(b1, &mut rng, n1);
            let t2 = if shg { t1 } else { tilt_of(b2, &mut rng, n2) };
            (t1, t2)
        })
        .collect();
    let jobs: Vec<(usize, usize)> = (0..nreal).flat_map(|r| (0..st.slices.len()).map(move |si| (r, si))).collect();
    let run_job = |&(r, si): &(usize, usize)| -> Job {
        let (t1, t2) = tilts[r];
        let (tt, rel, wgt) = st.slices[si];
        let mut a1 = init(b1, n1, b1.power_w * rel, t1);
        let mut a2 = if shg && shg_type1 { vec![] } else { init(b2, n2, b2.power_w * rel, t2) };
        let pin1 = power(&a1, n1);
        let pin2 = if a2.is_empty() { 0.0 } else { power(&a2, n2) };
        let in1_map: Vec<f64> = a1.iter().map(|z| z.norm_sqr()).collect();
        let mut a3 = vec![c(0.0, 0.0); n * n];
        let lin = |a: &mut Vec<C64>, p: &Vec<C64>| {
            if a.is_empty() {
                return;
            }
            fft2(&fwd, a, n);
            a.iter_mut().zip(p).for_each(|(z, q)| *z *= q);
            fft2(&inv, a, n);
            let s = 1.0 / (n * n) as f64;
            a.iter_mut().for_each(|z| *z *= s);
        };
        // symmetric split step: half linear step, then (nonlinear, full linear) × nz with the
        // last linear step halved — identical to half–NL–half per step, with half the FFTs
        lin(&mut a1, &h1);
        lin(&mut a2, &h2);
        lin(&mut a3, &h3);
        for step in 0..nz {
            // nonlinear step at z_mid (RK4, pointwise)
            let z = (step as f64 + 0.5) * dz_m;
            let i = c(0.0, 1.0);
            for k in 0..n * n {
                let f = |z: f64, x1: C64, x2: C64, x3: C64| -> (C64, C64, C64) {
                    let e = c(0.0, -dk_m * z).exp();
                    if shg && shg_type1 {
                        (i * g1 * x3 * x1.conj() * e, c(0.0, 0.0), i * g3 * x1 * x1 * e.conj())
                    } else {
                        (i * g1 * x3 * x2.conj() * e, i * g2 * x3 * x1.conj() * e, i * g3 * x1 * x2 * e.conj())
                    }
                };
                let x1 = a1[k];
                let x2 = if a2.is_empty() { c(0.0, 0.0) } else { a2[k] };
                let x3 = a3[k];
                let z0 = z - 0.5 * dz_m;
                let (k1a, k1b, k1c) = f(z0, x1, x2, x3);
                let hh = 0.5 * dz_m;
                let (k2a, k2b, k2c) = f(z0 + hh, x1 + k1a * hh, x2 + k1b * hh, x3 + k1c * hh);
                let (k3a, k3b, k3c) = f(z0 + hh, x1 + k2a * hh, x2 + k2b * hh, x3 + k2c * hh);
                let (k4a, k4b, k4c) = f(z0 + dz_m, x1 + k3a * dz_m, x2 + k3b * dz_m, x3 + k3c * dz_m);
                a1[k] = x1 + (k1a + k2a * 2.0 + k3a * 2.0 + k4a) * (dz_m / 6.0);
                if !a2.is_empty() {
                    a2[k] = x2 + (k1b + k2b * 2.0 + k3b * 2.0 + k4b) * (dz_m / 6.0);
                }
                a3[k] = x3 + (k1c + k2c * 2.0 + k3c * 2.0 + k4c) * (dz_m / 6.0);
            }
            let last = step + 1 == nz;
            lin(&mut a1, if last { &h1 } else { &prop1 });
            lin(&mut a2, if last { &h2 } else { &prop2 });
            lin(&mut a3, if last { &h3 } else { &prop3 });
        }
        let w = wgt / nreal as f64;
        let mut mom = [[0.0f64; 6]; 2];
        // spatial and angular moments of the generated field (reduced slopes, n₃ θ)
        let mut spec = a3.clone();
        fft2(&fwd, &mut spec, n);
        for iy in 0..n {
            for ix in 0..n {
                let kk = iy * n + ix;
                let ii = a3[kk].norm_sqr();
                let xs = [(ix as f64 - (n / 2) as f64) * d, (iy as f64 - (n / 2) as f64) * d];
                let si = spec[kk].norm_sqr();
                let us = [2.0 * PI * (ix as f64 - (n / 2) as f64) * df / k3 * n3, 2.0 * PI * (iy as f64 - (n / 2) as f64) * df / k3 * n3];
                for a in 0..2 {
                    mom[a][0] += ii * w;
                    mom[a][1] += ii * xs[a] * w;
                    mom[a][2] += ii * xs[a] * xs[a] * w;
                    // angular moments from the spectrum, normalised later by Σspec
                    mom[a][3] += si * us[a] * w;
                    mom[a][4] += si * us[a] * us[a] * w;
                }
            }
        }
        // ⟨x u⟩ via (1/k) Im(E* ∂E/∂x) (Wigner first moment), reduced by n₃
        for iy in 1..n - 1 {
            for ix in 1..n - 1 {
                let kk = iy * n + ix;
                let e = a3[kk];
                let dx = (a3[kk + 1] - a3[kk - 1]) / (2.0 * d);
                let dy = (a3[kk + n] - a3[kk - n]) / (2.0 * d);
                let xs = [(ix as f64 - (n / 2) as f64) * d, (iy as f64 - (n / 2) as f64) * d];
                let gx = (e.conj() * dx).im / k3 * n3;
                let gy = (e.conj() * dy).im / k3 * n3;
                mom[0][5] += xs[0] * gx * w;
                mom[1][5] += xs[1] * gy * w;
            }
        }
        Job {
            si,
            tt,
            w,
            pin: [pin1, pin2],
            pout: power(&a3, n3),
            left: [power(&a1, n1), if a2.is_empty() { 0.0 } else { power(&a2, n2) }],
            dep_num: a1.iter().map(|z| z.norm_sqr() * w).collect(),
            dep_den: in1_map.iter().map(|v| v * w).collect(),
            mom,
        }
    };
    let done: Vec<Job> = {
        use rayon::prelude::*;
        jobs.par_iter().map(run_job).collect()
    };
    for j in &done {
        let w = j.w;
        e_in += (j.pin[0] + j.pin[1]) * w;
        e_out += j.pout * w;
        e_in_each[0] += j.pin[0] * w;
        e_in_each[1] += j.pin[1] * w;
        e_left[0] += j.left[0] * w;
        e_left[1] += j.left[1] * w;
        dep_num.iter_mut().zip(&j.dep_num).for_each(|(a, b)| *a += b);
        dep_den.iter_mut().zip(&j.dep_den).for_each(|(a, b)| *a += b);
        t_mom.0 += j.pout * w;
        t_mom.1 += j.pout * w * j.tt;
        t_mom.2 += j.pout * w * j.tt * j.tt;
        slice_out[j.si] += j.pout / nreal as f64;
        for a in 0..2 {
            for m in 0..6 {
                mom[a][m] += j.mom[a][m];
            }
        }
    }
    // spectral sums need the same normalisation as spatial ones: Parseval factor N²
    let parseval = (n * n) as f64;
    res.efficiency = if e_in > 0.0 { e_out / e_in } else { 0.0 };
    res.p_out_peak_w = slice_out.iter().cloned().fold(0.0, f64::max);
    if st.slices.len() > 1 && t_mom.0 > 0.0 {
        let mt = t_mom.1 / t_mom.0;
        let var = (t_mom.2 / t_mom.0 - mt * mt).max(0.0);
        res.pulse_out_s = Some(2.0 * (2.0 * 2f64.ln()).sqrt() * var.sqrt());
    }
    res.transmitted_fraction = vec![if e_in_each[0] > 0.0 { e_left[0] / e_in_each[0] } else { 1.0 }, if e_in_each[1] > 0.0 { e_left[1] / e_in_each[1] } else { 1.0 }];
    res.depletion_map = dep_num.iter().zip(&dep_den).map(|(a, b)| if *b > 1e-30 { (a / b).clamp(0.0, 1.0) } else { 1.0 }).collect();
    for a in 0..2 {
        let m = &mom[a];
        if m[0] <= 0.0 {
            continue;
        }
        let cx = m[1] / m[0];
        let sxx = (m[2] / m[0] - cx * cx).max(0.0);
        let mu = m[3] / (m[0] * parseval);
        let suu = (m[4] / (m[0] * parseval) - mu * mu).max(1e-30);
        let sxu = m[5] / m[0] - cx * mu;
        res.centroid_mm[a] = cx;
        res.slope_rad[a] = mu;
        // propagate in air (reduced slopes): waist where d/dz (sxx + 2z sxu + z² suu) = 0
        let zw = -sxu / suu;
        let s0 = (sxx - sxu * sxu / suu).max(1e-30);
        res.waist_z_mm[a] = zw;
        res.w0_mm[a] = 2.0 * s0.sqrt();
        let lam0 = lam3 * 1e-3;
        res.m2[a] = (4.0 * PI / lam0 * (sxx * suu - sxu * sxu).max(0.0).sqrt()).max(1.0);
    }
    res
}

/// Collinear phase-matching solutions for a process in a uniaxial crystal.
#[derive(Clone, Debug, serde::Serialize)]
pub struct PhaseMatch {
    /// e.g. "o(1064) + o(1064) → e(532)"
    pub config: String,
    pub theta_deg: f64,
    pub d_eff_pm_v: Option<f64>,
    /// Crystal azimuth φ (deg) maximising |d_eff| at this θ, and that d_eff (pm/V).
    pub phi_opt_deg: Option<f64>,
    pub d_eff_opt_pm_v: Option<f64>,
    /// Walk-off angle of the extraordinary wave(s) at the generated wavelength (mrad).
    pub walkoff_mrad: f64,
}

/// Scan θ ∈ (0°, 90°) for zeros of Δk = k₁ + k₂ − k₃ (collinear, along the crystal z of the
/// beam) for `process` ("shg_i" | "shg_ii" | "sfg_i" | "sfg_ii"); λ₂ is ignored for SHG.
pub fn phase_match(mat: &Material, process: &str, lam1_um: f64, lam2_um: f64, phi_deg: f64) -> Vec<PhaseMatch> {
    let shg = process.starts_with("shg");
    let type_one = process.ends_with("_i");
    let lam2 = if shg { lam1_um } else { lam2_um };
    let lam3 = 1.0 / (1.0 / lam1_um + 1.0 / lam2);
    let negative = mat.index_e(1.0).map(|ne| ne.re < mat.index(1.0).re).unwrap_or(true);
    let (inp, out) = if negative { (Pol::O, Pol::E) } else { (Pol::E, Pol::O) };
    let other = if inp == Pol::O { Pol::E } else { Pol::O };
    let configs: Vec<(Pol, Pol)> = if type_one {
        vec![(inp, inp)]
    } else if shg {
        vec![(Pol::O, Pol::E)]
    } else {
        vec![(inp, other), (other, inp)]
    };
    let name = |p: Pol| if p == Pol::O { "o" } else { "e" };
    let axis = |t: f64| Vec3::new(t.sin(), 0.0, t.cos());
    let mut out_v = vec![];
    for (p1, p2) in configs {
        let dk = |t: f64| -> Option<f64> {
            Some(kz_mode(mat, p1, lam1_um, axis(t), 0.0, 0.0)? + kz_mode(mat, p2, lam2, axis(t), 0.0, 0.0)? - kz_mode(mat, out, lam3, axis(t), 0.0, 0.0)?)
        };
        let n = 900;
        let mut prev: Option<(f64, f64)> = None;
        for i in 1..n {
            let t = i as f64 / n as f64 * std::f64::consts::FRAC_PI_2;
            let Some(v) = dk(t) else {
                prev = None;
                continue;
            };
            if let Some((tp, vp)) = prev {
                if vp.signum() != v.signum() {
                    let (mut a, mut b, mut fa) = (tp, t, vp);
                    for _ in 0..60 {
                        let m = 0.5 * (a + b);
                        let fm = dk(m).unwrap_or(0.0);
                        if fm.signum() == fa.signum() {
                            a = m;
                            fa = fm;
                        } else {
                            b = m;
                        }
                    }
                    let th = 0.5 * (a + b);
                    let d = mat.chi2.as_ref().map(|c| c.d_eff(type_one && negative, th, phi_deg.to_radians()).abs());
                    let best = mat.chi2.as_ref().map(|c| {
                        (0..=360)
                            .map(|i| i as f64 * 0.5)
                            .map(|p| (p, c.d_eff(type_one && negative, th, p.to_radians()).abs()))
                            .fold((0.0, -1.0), |a, b| if b.1 > a.1 + 1e-12 { b } else { a })
                    });
                    out_v.push(PhaseMatch {
                        config: format!("{}({:.1}) + {}({:.1}) → {}({:.1})", name(p1), lam1_um * 1e3, name(p2), lam2 * 1e3, name(out), lam3 * 1e3),
                        theta_deg: th.to_degrees(),
                        d_eff_pm_v: d,
                        phi_opt_deg: best.map(|b| b.0),
                        d_eff_opt_pm_v: best.map(|b| b.1),
                        walkoff_mrad: walkoff(mat, lam3, axis(th)) * 1e3,
                    });
                }
            }
            prev = Some((t, v));
        }
    }
    out_v
}
