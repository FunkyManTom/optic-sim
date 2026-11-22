//! Optical breakdown (ionisation) and self-focusing risk estimates for the ambient gas.
//!
//! Air-breakdown intensity thresholds depend strongly on pulse duration, wavelength and
//! cleanliness (aerosols/dust lower ns thresholds by 1–3 orders of magnitude). The table below
//! is an order-of-magnitude compilation for clean atmospheric air at 1064 nm:
//!   fs regime: multiphoton/tunnel ionisation of O₂, plasma at ~10¹⁴ W/cm² (≈ filament clamping
//!   intensity 5·10¹³ W/cm²); ps: 10¹³; ns (Nd:YAG, 10 ns): ~2·10¹¹ W/cm²; long pulses / CW
//!   initiation: ~10¹⁰ W/cm² (C. G. Morgan, Rep. Prog. Phys. 38, 621 (1975); Y. P. Raizer,
//!   "Laser-Induced Discharge Phenomena" (1977); A. Couairon & A. Mysyrowicz, Phys. Rep. 441,
//!   47 (2007)).
//! For τ ≳ 100 ps (avalanche / inverse-bremsstrahlung dominated) thresholds scale ≈ λ⁻².
//! The "caution" level is 100× (long pulses) to 10× (fs) lower to cover dust-seeded breakdown.

use serde::Serialize;

/// (pulse duration s, likely-breakdown intensity W/cm² at 1064 nm, clean air)
const TABLE: [(f64, f64); 8] = [
    (1e-13, 1e14),
    (1e-12, 3e13),
    (1e-11, 1e13),
    (1e-10, 2e12),
    (1e-9, 5e11),
    (1e-8, 2e11),
    (1e-7, 5e10),
    (1e-6, 2e10),
];

fn lerp_log(x: f64, x0: f64, x1: f64, y0: f64, y1: f64) -> f64 {
    let t = ((x.ln() - x0.ln()) / (x1.ln() - x0.ln())).clamp(0.0, 1.0);
    (y0.ln() + t * (y1.ln() - y0.ln())).exp()
}

/// (likely, caution) thresholds in W/cm² for air. `duration_s` None = CW.
pub fn air_thresholds(duration_s: Option<f64>, wl_um: f64) -> (f64, f64) {
    let tau = duration_s.unwrap_or(1.0).max(1e-15);
    let base = if tau <= TABLE[0].0 {
        TABLE[0].1
    } else if tau >= TABLE[7].0 {
        TABLE[7].1
    } else {
        let i = TABLE.iter().position(|r| r.0 >= tau).unwrap();
        lerp_log(tau, TABLE[i - 1].0, TABLE[i].0, TABLE[i - 1].1, TABLE[i].1)
    };
    // wavelength exponent: 0 for ≤ 1 ps (multiphoton), 2 for ≥ 100 ps (cascade)
    let p = ((tau.log10() + 12.0) / 2.0).clamp(0.0, 1.0) * 2.0;
    let likely = base * (1.064 / wl_um).powf(p);
    let caution_factor = 10f64.powf(1.0 + ((tau.log10() + 12.0) / 2.0).clamp(0.0, 1.0));
    (likely, likely / caution_factor)
}

/// Critical power for self-focusing in air, P_cr = 3.77 λ² / (8π n₀ n₂), with
/// n₂(air) ≈ 3·10⁻²³ m²/W (≈800 nm, weakly dispersive). Returns watts.
pub fn air_self_focusing_power(wl_um: f64) -> f64 {
    let l = wl_um * 1e-6;
    3.77 * l * l / (8.0 * std::f64::consts::PI * 1.0003 * 3.0e-23)
}

#[derive(Clone, Debug, Serialize)]
pub struct BreakdownAssessment {
    pub peak_power_w: f64,
    pub max_intensity_w_cm2: f64,
    /// Location of the maximum along the beam path (path length mm, world position).
    pub max_at_s: f64,
    pub max_at_pos: [f64; 3],
    pub likely_w_cm2: f64,
    pub caution_w_cm2: f64,
    /// "ok" | "caution" | "likely"
    pub level: String,
    pub self_focusing_power_w: f64,
    pub note: String,
}
