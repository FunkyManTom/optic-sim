//! Rough beam-dump heating model.
//!
//! Bulk: lumped capacitance  m c dT/dt = P_abs − h A (T − T_a) − ε σ A (T⁴ − T_a⁴),
//! valid when the Biot number h(V/A)/k ≪ 1 (reported).
//! Spot: steady-state centre temperature rise of a Gaussian heat source (1/e² radius w) on a
//! semi-infinite solid, ΔT = P / (√(2π) k w) (Lax, J. Appl. Phys. 48, 3919 (1977)), added on
//! top of the bulk temperature as an upper-end estimate of the hottest point.

use crate::build::DumpDef;
use serde::Serialize;

const SIGMA: f64 = 5.670_374_419e-8;

#[derive(Clone, Debug, Serialize)]
pub struct ThermalResult {
    pub id: String,
    pub material: String,
    pub absorbed_w: f64,
    pub mass_kg: f64,
    pub heat_capacity_j_per_k: f64,
    pub steady_state_c: f64,
    /// Linearised 1/e time constant around ambient (s).
    pub time_constant_s: f64,
    pub end_temp_c: f64,
    pub spot_radius_mm: f64,
    pub spot_rise_k: f64,
    pub peak_estimate_c: f64,
    pub biot: f64,
    pub max_temp_c: Option<f64>,
    pub warnings: Vec<String>,
    /// (time s, bulk temperature °C)
    pub curve: Vec<[f64; 2]>,
}

pub fn simulate(d: &DumpDef, p_abs: f64, spot_w_mm: f64) -> ThermalResult {
    let th = &d.thermal;
    let m = th.density * d.volume_m3;
    let cap = m * th.heat_capacity;
    let ta = d.ambient_c + 273.15;
    let a = d.area_m2;
    let net = |t: f64| p_abs - d.h * a * (t - ta) - th.emissivity * SIGMA * a * (t.powi(4) - ta.powi(4));

    // steady state by bisection (net is monotonically decreasing in T)
    let (mut lo, mut hi) = (ta, ta + 1.0);
    while net(hi) > 0.0 && hi < 1e6 {
        hi = ta + (hi - ta) * 2.0;
    }
    for _ in 0..200 {
        let mid = 0.5 * (lo + hi);
        if net(mid) > 0.0 { lo = mid } else { hi = mid }
    }
    let t_ss = 0.5 * (lo + hi);

    let g_lin = d.h * a + 4.0 * th.emissivity * SIGMA * a * ta.powi(3);
    let tau = if g_lin > 0.0 { cap / g_lin } else { f64::INFINITY };

    // RK4 transient with step limited by the local time constant
    let mut curve = vec![[0.0, d.ambient_c]];
    let mut t = ta;
    let mut time = 0.0;
    let n_out = 400;
    let dt_out = d.duration_s / n_out as f64;
    for _ in 0..n_out {
        let target = time + dt_out;
        while time < target - 1e-12 {
            let g = d.h * a + 4.0 * th.emissivity * SIGMA * a * t.powi(3);
            let tau_loc = 0.05 * cap / g.max(1e-12);
            if tau_loc < 1e-6 * dt_out {
                // local time constant far below the output step: the block follows its
                // quasi-steady state (avoids millions of stiff RK4 steps)
                t = t_ss;
                time = target;
                break;
            }
            let f = |x: f64| net(x) / cap;
            let k1 = f(t);
            // explicit steps must not overshoot when heating is fast compared with cooling
            let dt_heat = 0.02 * ((t - ta).abs() + 1.0) / k1.abs().max(1e-300);
            let dt = tau_loc.min(dt_heat).min(target - time);
            let k2 = f(t + 0.5 * dt * k1);
            let k3 = f(t + 0.5 * dt * k2);
            let k4 = f(t + dt * k3);
            t += dt / 6.0 * (k1 + 2.0 * k2 + 2.0 * k3 + k4);
            time += dt;
        }
        curve.push([time, t - 273.15]);
    }

    let w_m = (spot_w_mm * 1e-3).max(1e-6);
    let spot = p_abs / ((2.0 * std::f64::consts::PI).sqrt() * th.conductivity * w_m);
    let lc = d.volume_m3 / a;
    let biot = d.h * lc / th.conductivity;
    let mut warnings = vec![];
    if biot > 0.1 {
        warnings.push(format!("Biot number {biot:.2} > 0.1: lumped model underestimates internal gradients"));
    }
    let peak = t.max(t_ss.min(t)) - 273.15 + spot;
    if let Some(mx) = th.max_temp_c {
        if t_ss - 273.15 + spot > mx {
            warnings.push(format!("steady-state peak estimate exceeds the material limit ({mx:.0} °C)"));
        }
    }
    let fluence_w_cm2 = p_abs / (std::f64::consts::PI * (spot_w_mm * 0.1).powi(2) / 2.0).max(1e-12);
    if fluence_w_cm2 > 1e3 {
        warnings.push(format!("peak irradiance ≈ {fluence_w_cm2:.2e} W/cm² — check surface damage threshold"));
    }
    ThermalResult {
        id: d.id.clone(),
        material: d.material_name.clone(),
        absorbed_w: p_abs,
        mass_kg: m,
        heat_capacity_j_per_k: cap,
        steady_state_c: t_ss - 273.15,
        time_constant_s: tau,
        end_temp_c: t - 273.15,
        spot_radius_mm: spot_w_mm,
        spot_rise_k: spot,
        peak_estimate_c: peak,
        biot,
        max_temp_c: th.max_temp_c,
        warnings,
        curve,
    }
}
