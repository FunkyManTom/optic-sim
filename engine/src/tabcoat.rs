//! Measured (tabulated) coatings: R(λ) and optionally T(λ) curves at one or more angles of
//! incidence, e.g. vendor raw data.
//!
//! Angular model: a thin-film feature measured at wavelength λ₀ and angle θ₀ (in air) moves to
//! λ(θ) = λ₀ · f(θ)/f(θ₀), f(θ) = √(1 − sin²θ / n_eff²)  (blue shift of a tilted multilayer;
//! H. A. Macleod, "Thin-Film Optical Filters", 5th ed. (CRC, 2018), §"Tilted filters").
//! s and p have their own n_eff. Between two measured angles the two shifted curves are
//! interpolated linearly in θ; outside the measured range the nearest curve is shifted.
//! Where a polarisation has curves at two angles, n_eff is fitted to their relative shift.
//!
//! Metal films are not interference stacks, so their curves are not shifted: between measured
//! angles they are interpolated, beyond them scaled by the Fresnel ratio R_F(θ)/R_F(θ_meas) of
//! the bulk metal (catalogue n + ik; any protective overcoat is neglected).
//!
//! A fitted n_eff is accepted only if it is physically plausible (1.38–2.4: between MgF₂/SiO₂
//! and TiO₂-class high-index films), the shift reduces the RMS mismatch at least 2× versus no
//! shift, and the large-angle curve varies by ≥ 2 % R in the overlap; otherwise 1.7 is used and
//! flagged.
//!
//! Remainder: if T is not given, a dielectric stack is lossless (T = 1 − R) and a metal film
//! opaque (A = 1 − R). If T is given, A = 1 − R − T (R + T > 1 from measurement noise is
//! renormalised).

use crate::material::Material;
use crate::math::c;
use crate::scene::{CurvePol, TabulatedCoating, TabulatedKind};

/// Effective index used when it cannot be fitted (typical oxide stacks lie between SiO₂ 1.45
/// and Ta₂O₅/HfO₂ ≈ 2). Flagged as assumed wherever it is used.
pub const DEFAULT_N_EFF: f64 = 1.7;

#[derive(Clone, Debug)]
struct Curve {
    aoi: f64, // rad
    explicit: bool,
    wl: Vec<f64>, // nm, ascending
    r: Vec<f64>,
    t: Option<Vec<f64>>,
}

impl Curve {
    fn covers(&self, wl: f64) -> bool {
        wl >= self.wl[0] && wl <= *self.wl.last().unwrap()
    }
    fn mean_step(&self) -> f64 {
        (self.wl.last().unwrap() - self.wl[0]) / (self.wl.len().max(2) - 1) as f64
    }
}

fn interp(x: &[f64], y: &[f64], v: f64) -> f64 {
    if v <= x[0] {
        return y[0];
    }
    let n = x.len();
    if v >= x[n - 1] {
        return y[n - 1];
    }
    let i = x.partition_point(|&a| a <= v).max(1);
    let f = (v - x[i - 1]) / (x[i] - x[i - 1]);
    y[i - 1] + f * (y[i] - y[i - 1])
}

fn f_shift(sin_t: f64, n: f64) -> f64 {
    (1.0 - (sin_t / n).powi(2)).max(1e-12).sqrt()
}

/// How an n_eff value was obtained.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NEffOrigin {
    User,
    Fitted,
    Assumed,
}

#[derive(Clone, Debug)]
pub struct TabModel {
    pub name: String,
    pub kind: TabulatedKind,
    /// Curves usable for s (index 0) and p (index 1).
    curves: [Vec<Curve>; 2],
    pub n_eff: [f64; 2],
    pub n_eff_origin: [NEffOrigin; 2],
    pub fit: [Option<FitQuality>; 2],
    /// Why a fit was rejected (per polarisation), if it was.
    pub fit_note: [Option<String>; 2],
    /// Metal used for the Fresnel extrapolation of metal films.
    pub metal: Option<Material>,
    /// Measured AOI range (deg).
    pub aoi_range_deg: [f64; 2],
    /// Wavelength range covered by any curve (nm).
    pub wl_range_nm: [f64; 2],
}

pub struct TabEval {
    pub r: [f64; 2],
    pub t: [f64; 2],
}

impl TabModel {
    pub fn new(c: &TabulatedCoating, metal: Option<Material>) -> Result<TabModel, String> {
        if c.curves.is_empty() {
            return Err(format!("tabulated coating '{}' has no curves", c.name));
        }
        let mut curves: [Vec<Curve>; 2] = [vec![], vec![]];
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        let (mut alo, mut ahi) = (f64::MAX, f64::MIN);
        for cc in &c.curves {
            if cc.wl_nm.len() < 2 || cc.wl_nm.len() != cc.r.len() || cc.t.as_ref().is_some_and(|t| t.len() != cc.r.len()) {
                return Err(format!("tabulated coating '{}': a curve has mismatched or too few points", c.name));
            }
            if !(0.0..90.0).contains(&cc.aoi_deg) {
                return Err(format!("tabulated coating '{}': AOI {}° out of range", c.name, cc.aoi_deg));
            }
            let mut idx: Vec<usize> = (0..cc.wl_nm.len()).collect();
            idx.sort_by(|&a, &b| cc.wl_nm[a].total_cmp(&cc.wl_nm[b]));
            idx.dedup_by(|a, b| cc.wl_nm[*a] == cc.wl_nm[*b]);
            let curve = Curve {
                aoi: cc.aoi_deg.to_radians(),
                explicit: cc.pol != CurvePol::Unpolarized,
                wl: idx.iter().map(|&i| cc.wl_nm[i]).collect(),
                r: idx.iter().map(|&i| cc.r[i].clamp(0.0, 1.0)).collect(),
                t: cc.t.as_ref().map(|t| idx.iter().map(|&i| t[i].clamp(0.0, 1.0)).collect()),
            };
            lo = lo.min(curve.wl[0]);
            hi = hi.max(*curve.wl.last().unwrap());
            alo = alo.min(cc.aoi_deg);
            ahi = ahi.max(cc.aoi_deg);
            match cc.pol {
                CurvePol::S => curves[0].push(curve),
                CurvePol::P => curves[1].push(curve),
                CurvePol::Unpolarized => {
                    curves[0].push(curve.clone());
                    curves[1].push(curve);
                }
            }
        }
        let mut m = TabModel {
            name: c.name.clone(),
            kind: c.kind,
            curves,
            n_eff: [DEFAULT_N_EFF; 2],
            n_eff_origin: [NEffOrigin::Assumed; 2],
            fit: [None, None],
            fit_note: [None, None],
            metal: None,
            aoi_range_deg: [alo, ahi],
            wl_range_nm: [lo, hi],
        };
        m.metal = metal;
        if m.kind == TabulatedKind::Metal && m.metal.is_none() {
            return Err(format!("tabulated metal coating '{}' needs a catalogue metal for the angular extrapolation", c.name));
        }
        match c.n_eff {
            _ if m.kind == TabulatedKind::Metal => {}
            Some(n) => {
                if n.iter().any(|&x| !(1.0..=5.0).contains(&x)) {
                    return Err(format!("tabulated coating '{}': n_eff must lie in 1–5", c.name));
                }
                m.n_eff = n;
                m.n_eff_origin = [NEffOrigin::User; 2];
            }
            None => {
                for q in 0..2 {
                    m.fit[q] = fit_n_eff(&m.curves[q]);
                    let Some(f) = m.fit[q] else { continue };
                    let reject = if f.at_bound || !(1.38..=2.4).contains(&f.n) {
                        Some(format!("fitted n_eff {:.2} is outside the plausible 1.38–2.4", f.n))
                    } else if f.rms_no_shift < 2.0 * f.rms {
                        Some(format!("the shift explains too little (RMS {:.4} vs {:.4} unshifted)", f.rms, f.rms_no_shift))
                    } else if f.r_span < 0.02 {
                        Some(format!("the curve is too flat to fit ({:.2} % R peak-to-peak)", 100.0 * f.r_span))
                    } else {
                        None
                    };
                    match reject {
                        None => {
                            m.n_eff[q] = f.n;
                            m.n_eff_origin[q] = NEffOrigin::Fitted;
                        }
                        Some(r) => m.fit_note[q] = Some(r),
                    }
                }
            }
        }
        Ok(m)
    }

    /// Power coefficients [s, p] at vacuum wavelength `wl_nm` for an angle of incidence whose
    /// sine in air is `sin_air` (n·sinθ is invariant through the stack, so light arriving from
    /// the substrate side uses its equivalent air angle).
    pub fn eval(&self, wl_nm: f64, sin_air: f64) -> TabEval {
        let sin_air = sin_air.clamp(0.0, 1.0);
        let theta = sin_air.asin();
        let mut r = [0.0; 2];
        let mut t = [0.0; 2];
        let metal = self.kind == TabulatedKind::Metal;
        for q in 0..2 {
            let n = self.n_eff[q];
            // wavelength on a curve measured at `aoi` that corresponds to (wl_nm, θ)
            let shift = |aoi: f64| if metal { 1.0 } else { f_shift(aoi.sin(), n) / f_shift(sin_air, n) };
            // per measured AOI: the best curve covering the shifted wavelength
            let mut at: Vec<(f64, f64, Option<f64>)> = vec![]; // (aoi, R, T)
            let mut best: Vec<&Curve> = vec![];
            for cv in &self.curves[q] {
                let wl0 = wl_nm * shift(cv.aoi);
                if !cv.covers(wl0) {
                    continue;
                }
                match best.iter().position(|b| (b.aoi - cv.aoi).abs() < 1e-9) {
                    Some(i) => {
                        let b = best[i];
                        let better = (cv.explicit && !b.explicit) || (cv.explicit == b.explicit && cv.mean_step() < b.mean_step());
                        if better {
                            best[i] = cv;
                        }
                    }
                    None => best.push(cv),
                }
            }
            for cv in best {
                let wl0 = wl_nm * shift(cv.aoi);
                at.push((cv.aoi, interp(&cv.wl, &cv.r, wl0), cv.t.as_ref().map(|tt| interp(&cv.wl, tt, wl0))));
            }
            if at.is_empty() {
                // outside every curve: nearest data point of the nearest curve (warned at build)
                let cv = self.curves[q]
                    .iter()
                    .min_by(|a, b| dist_out(a, wl_nm).total_cmp(&dist_out(b, wl_nm)))
                    .unwrap();
                at.push((cv.aoi, interp(&cv.wl, &cv.r, wl_nm), cv.t.as_ref().map(|tt| interp(&cv.wl, tt, wl_nm))));
            }
            at.sort_by(|a, b| a.0.total_cmp(&b.0));
            let pick = |i: usize| at[i];
            // metal beyond the measured angles: Fresnel ratio of the bulk metal
            let fres = |a: (f64, f64, Option<f64>)| -> (f64, Option<f64>) {
                match (&self.metal, metal) {
                    (Some(mt), true) => {
                        let nm = mt.index(wl_nm * 1e-3);
                        let rf = |th: f64| {
                            let f = crate::thinfilm::fresnel(c(1.0, 0.0), nm, th.cos(), wl_nm * 1e-3);
                            if q == 0 { f.big_rs } else { f.big_rp }
                        };
                        let r0 = rf(a.0);
                        ((a.1 * rf(theta) / r0.max(1e-12)).min(1.0), a.2)
                    }
                    _ => (a.1, a.2),
                }
            };
            let (rq, tq) = if theta <= at[0].0 || at.len() == 1 {
                if theta <= at[0].0 { fres(pick(0)) } else { fres(pick(0)) }
            } else if theta >= at[at.len() - 1].0 {
                fres(pick(at.len() - 1))
            } else {
                let i = at.partition_point(|a| a.0 <= theta).clamp(1, at.len() - 1);
                let (a, b) = (pick(i - 1), pick(i));
                let w = (theta - a.0) / (b.0 - a.0);
                let tt = match (a.2, b.2) {
                    (Some(x), Some(y)) => Some(x + w * (y - x)),
                    _ => None,
                };
                (a.1 + w * (b.1 - a.1), tt)
            };
            let (rq, tq) = match (tq, self.kind) {
                (Some(tv), _) => {
                    let s = rq + tv;
                    if s > 1.0 { (rq / s, tv / s) } else { (rq, tv) }
                }
                (None, TabulatedKind::Dielectric) => (rq, 1.0 - rq),
                (None, TabulatedKind::Metal) => (rq, 0.0),
            };
            r[q] = rq;
            t[q] = tq;
        }
        TabEval { r, t }
    }

    /// Does any curve cover `wl_nm` at its own measurement angle?
    pub fn covers(&self, wl_nm: f64) -> bool {
        self.curves.iter().flatten().any(|c| c.covers(wl_nm))
    }
}

fn dist_out(c: &Curve, wl: f64) -> f64 {
    if wl < c.wl[0] { c.wl[0] - wl } else { (wl - c.wl.last().unwrap()).max(0.0) }
}

/// Fit n_eff so that the curve at the smaller AOI, blue-shifted to the larger AOI, matches the
/// curve measured there (least squares in R over the overlapping wavelengths). Uses the pair of
/// curves with the widest angular separation and enough overlap; None if no such pair exists
/// or the best fit sits on the search bounds (no measurable shift).
fn fit_n_eff(curves: &[Curve]) -> Option<FitQuality> {
    let mut best_pair: Option<(&Curve, &Curve, f64)> = None;
    for a in curves {
        for b in curves {
            if b.aoi - a.aoi < 10f64.to_radians() {
                continue;
            }
            let lo = a.wl[0].max(b.wl[0]);
            let hi = a.wl.last().unwrap().min(*b.wl.last().unwrap());
            if hi - lo <= 0.0 {
                continue;
            }
            let sep = b.aoi - a.aoi;
            if best_pair.is_none_or(|p| sep > p.2 || (sep == p.2 && (hi - lo) > 0.0 && b.explicit)) {
                best_pair = Some((a, b, sep));
            }
        }
    }
    let (a, b, _) = best_pair?;
    let cost = |n: f64| {
        let k = f_shift(a.aoi.sin(), n) / f_shift(b.aoi.sin(), n); // λ_a = λ_b · k
        let (mut s, mut m) = (0.0, 0usize);
        for (i, &wl) in b.wl.iter().enumerate() {
            let wa = wl * k;
            if a.covers(wa) {
                let d = interp(&a.wl, &a.r, wa) - b.r[i];
                s += d * d;
                m += 1;
            }
        }
        if m < 5 { f64::INFINITY } else { s / m as f64 }
    };
    let (lo, hi) = (1.2, 3.5);
    let mut best = (f64::INFINITY, lo);
    let steps = 460;
    for i in 0..=steps {
        let n = lo + (hi - lo) * i as f64 / steps as f64;
        let c = cost(n);
        if c < best.0 {
            best = (c, n);
        }
    }
    if !best.0.is_finite() {
        return None;
    }
    // golden-section refinement around the grid minimum
    let h = (hi - lo) / steps as f64;
    let (mut x0, mut x1) = ((best.1 - h).max(lo), (best.1 + h).min(hi));
    let g = 0.5 * (5f64.sqrt() - 1.0);
    for _ in 0..40 {
        let (c, d) = (x1 - g * (x1 - x0), x0 + g * (x1 - x0));
        if cost(c) < cost(d) { x1 = d } else { x0 = c }
    }
    let n = 0.5 * (x0 + x1);
    let span = {
        let (mn, mx) = b.r.iter().fold((f64::MAX, f64::MIN), |m, &v| (m.0.min(v), m.1.max(v)));
        mx - mn
    };
    // no shift at all = n_eff → ∞
    Some(FitQuality { n, rms: cost(n).sqrt(), rms_no_shift: cost(1e9).sqrt(), r_span: span, at_bound: n <= lo + 2.0 * h || n >= hi - 2.0 * h })
}

/// Diagnostics of an n_eff fit.
#[derive(Clone, Copy, Debug)]
pub struct FitQuality {
    pub n: f64,
    /// RMS difference in R of the shifted small-angle curve vs the large-angle curve.
    pub rms: f64,
    /// Same without any shift.
    pub rms_no_shift: f64,
    /// Peak-to-peak R of the large-angle curve.
    pub r_span: f64,
    pub at_bound: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::CoatingCurve;

    /// Synthetic edge filter: R = 1 for λ < λ_edge(θ), 0 above, smooth over 5 nm.
    fn edge(aoi: f64, n: f64, pol: CurvePol) -> CoatingCurve {
        let e0 = 600.0; // edge at normal incidence
        let e = e0 * f_shift(aoi.to_radians().sin(), n);
        let wl: Vec<f64> = (0..=400).map(|i| 400.0 + i as f64).collect();
        let r = wl.iter().map(|&l| 0.5 * (1.0 - ((l - e) / 5.0).tanh())).collect();
        CoatingCurve { aoi_deg: aoi, pol, wl_nm: wl, r, t: None }
    }

    #[test]
    fn fits_n_eff_and_shifts() {
        let c = TabulatedCoating {
            name: "edge".into(),
            source: String::new(),
            kind: TabulatedKind::Dielectric,
            curves: vec![edge(8.0, 1.8, CurvePol::Unpolarized), edge(45.0, 1.8, CurvePol::S), edge(45.0, 1.6, CurvePol::P)],
            n_eff: None,
            fresnel_metal: None,
        };
        let m = TabModel::new(&c, None).unwrap();
        assert_eq!(m.n_eff_origin, [NEffOrigin::Fitted; 2]);
        assert!((m.n_eff[0] - 1.8).abs() < 0.01, "s n_eff {}", m.n_eff[0]);
        // p: 8° curve was generated with 1.8 but the 45° one with 1.6; the fit lands in between
        assert!(m.n_eff[1] > 1.55 && m.n_eff[1] < 1.85, "p n_eff {}", m.n_eff[1]);
        // at 60° (beyond the data) the s edge sits at 600·f(60°, 1.8)
        let e60 = 600.0 * f_shift(60f64.to_radians().sin(), 1.8);
        let ev = m.eval(e60, 60f64.to_radians().sin());
        assert!((ev.r[0] - 0.5).abs() < 0.02, "R_s at shifted edge = {}", ev.r[0]);
        assert!((ev.r[0] + ev.t[0] - 1.0).abs() < 1e-12, "lossless");
    }

    #[test]
    fn metal_and_measured_t() {
        let mut cv = edge(12.0, 1.7, CurvePol::Unpolarized);
        cv.r.iter_mut().for_each(|r| *r = 0.95);
        let silver = crate::material::find("Silver").unwrap();
        let m = TabModel::new(&TabulatedCoating { name: "m".into(), source: String::new(), kind: TabulatedKind::Metal, curves: vec![cv.clone()], n_eff: None, fresnel_metal: Some("Silver".into()) }, Some(silver.clone())).unwrap();
        // at the measured angle: unchanged
        let ev = m.eval(500.0, 12f64.to_radians().sin());
        assert!((ev.r[0] - 0.95).abs() < 1e-12 && ev.t[0] == 0.0);
        // beyond it: × R_F(θ)/R_F(12°) of bulk silver, s and p separately
        let th = 60f64.to_radians();
        let ev = m.eval(500.0, th.sin());
        let nm = silver.index(0.5);
        let f = |a: f64| crate::thinfilm::fresnel(c(1.0, 0.0), nm, a.cos(), 0.5);
        let a0 = 12f64.to_radians();
        assert!((ev.r[0] - 0.95 * f(th).big_rs / f(a0).big_rs).abs() < 1e-12, "s Fresnel ratio");
        assert!((ev.r[1] - 0.95 * f(th).big_rp / f(a0).big_rp).abs() < 1e-12, "p Fresnel ratio");
        assert!(ev.r[0] > 0.95 && ev.r[1] < 0.95, "s rises, p dips");
        cv.t = Some(vec![0.04; cv.r.len()]);
        let m = TabModel::new(&TabulatedCoating { name: "d".into(), source: String::new(), kind: TabulatedKind::Dielectric, curves: vec![cv], n_eff: None, fresnel_metal: None }, None).unwrap();
        assert_eq!(m.n_eff_origin, [NEffOrigin::Assumed; 2]);
        let ev = m.eval(500.0, 0.2);
        assert!((ev.t[1] - 0.04).abs() < 1e-12, "measured T used, A = 1 − R − T = 1 %");
    }
}
