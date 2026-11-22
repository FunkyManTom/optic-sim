//! Coherent thin-film transfer-matrix method (TMM) for isotropic multilayers.
//!
//! Follows S. J. Byrnes, "Multilayer optical calculations", arXiv:1603.02720, with the
//! convention n = n' + i k (k > 0 lossy), e^{-iωt}, and the Fresnel sign convention
//!   r_s = (nᵢcosθᵢ − n_t cosθ_t)/(nᵢcosθᵢ + n_t cosθ_t)
//!   r_p = (n_t cosθᵢ − nᵢcosθ_t)/(n_t cosθᵢ + nᵢcosθ_t)
//! which is the convention of the 3D polarisation ray-tracing matrices with p̂ = k̂ × ŝ
//! (Chipman, Lam & Young, "Polarized Light and Optical Systems", 2018).
//! A bare interface is simply the zero-layer case.

use crate::math::{C0, C1, C64, c};

#[derive(Clone, Copy, Debug)]
pub struct FresnelResult {
    /// Complex amplitude coefficients.
    pub rs: C64,
    pub rp: C64,
    pub ts: C64,
    pub tp: C64,
    /// Power reflectance / transmittance.
    pub big_rs: f64,
    pub big_rp: f64,
    pub big_ts: f64,
    pub big_tp: f64,
    /// cos θ in the exit medium (complex in general).
    pub cos_t: C64,
}

/// Is this (n, cosθ) pair a forward-propagating (or forward-decaying) wave?
fn is_forward(n: C64, cos_t: C64) -> bool {
    let nc = n * cos_t;
    if nc.im.abs() > 1e-12 { nc.im > 0.0 } else { nc.re > 0.0 }
}

fn cos_in_layer(n0_sin0: C64, n: C64) -> C64 {
    let s = n0_sin0 / n;
    let mut ct = (C1 - s * s).sqrt();
    if !is_forward(n, ct) {
        ct = -ct;
    }
    ct
}

/// Coherent TMM.
/// * `ns`: refractive indices [incident, layer1, …, layerN, exit]
/// * `ds_um`: physical thicknesses of the N layers in µm
/// * `cos0`: cosine of the angle of incidence in the incident medium (real, ≥ 0)
/// * `wl_um`: vacuum wavelength
pub fn tmm(ns: &[C64], ds_um: &[f64], cos0: f64, wl_um: f64) -> FresnelResult {
    debug_assert_eq!(ns.len(), ds_um.len() + 2);
    let n0 = ns[0];
    let sin0 = (1.0 - cos0 * cos0).max(0.0).sqrt();
    let n0s = n0 * sin0;
    let coss: Vec<C64> = ns
        .iter()
        .enumerate()
        .map(|(i, &n)| if i == 0 { c(cos0, 0.0) } else { cos_in_layer(n0s, n) })
        .collect();
    let m = ns.len();

    let interface = |i: usize, j: usize, p: bool| -> (C64, C64) {
        let (ni, nj, ci, cj) = (ns[i], ns[j], coss[i], coss[j]);
        if !p {
            let den = ni * ci + nj * cj;
            ((ni * ci - nj * cj) / den, (ni * ci * 2.0) / den)
        } else {
            let den = nj * ci + ni * cj;
            ((nj * ci - ni * cj) / den, (ni * ci * 2.0) / den)
        }
    };

    let mut out = [(C0, C0); 2];
    for (pi, p) in [false, true].into_iter().enumerate() {
        let (r01, t01) = interface(0, 1, p);
        // M = (1/t01) [[1, r01], [r01, 1]]
        let inv = C1 / t01;
        let mut mm = [[inv, r01 * inv], [r01 * inv, inv]];
        for i in 1..m - 1 {
            let kz = ns[i] * coss[i] * (2.0 * std::f64::consts::PI / wl_um);
            let mut delta = kz * ds_um[i - 1];
            // Avoid overflow for very thick opaque layers (as in Byrnes' implementation).
            if delta.im > 35.0 {
                delta = c(delta.re, 35.0);
            }
            let em = (c(0.0, -1.0) * delta).exp();
            let ep = (c(0.0, 1.0) * delta).exp();
            let (r, t) = interface(i, i + 1, p);
            let it = C1 / t;
            // L = (1/t) [[e^{-iδ}, 0],[0, e^{iδ}]] · [[1, r],[r, 1]]
            let l = [[em * it, em * r * it], [ep * r * it, ep * it]];
            mm = [
                [mm[0][0] * l[0][0] + mm[0][1] * l[1][0], mm[0][0] * l[0][1] + mm[0][1] * l[1][1]],
                [mm[1][0] * l[0][0] + mm[1][1] * l[1][0], mm[1][0] * l[0][1] + mm[1][1] * l[1][1]],
            ];
        }
        out[pi] = (mm[1][0] / mm[0][0], C1 / mm[0][0]);
    }
    let (rs, ts) = out[0];
    let (rp, tp) = out[1];
    let nf = ns[m - 1];
    let cf = coss[m - 1];
    let c0 = c(cos0, 0.0);
    let denom_s = (n0 * c0).re;
    let denom_p = (n0 * c0.conj()).re;
    let big_ts = if denom_s > 0.0 { (ts.norm_sqr() * (nf * cf).re / denom_s).max(0.0) } else { 0.0 };
    let big_tp = if denom_p > 0.0 { (tp.norm_sqr() * (nf * cf.conj()).re / denom_p).max(0.0) } else { 0.0 };
    FresnelResult {
        rs,
        rp,
        ts,
        tp,
        big_rs: rs.norm_sqr().min(1.0),
        big_rp: rp.norm_sqr().min(1.0),
        big_ts: big_ts.min(1.0),
        big_tp: big_tp.min(1.0),
        cos_t: cf,
    }
}

/// Plain Fresnel interface (zero layers).
pub fn fresnel(n1: C64, n2: C64, cos0: f64, wl_um: f64) -> FresnelResult {
    tmm(&[n1, n2], &[], cos0, wl_um)
}
