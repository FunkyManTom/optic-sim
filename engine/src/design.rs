//! Design workflow: merit functions, optimisation (bounded Nelder–Mead) and tolerancing
//! (one-at-a-time sensitivities + Monte-Carlo yield).
//!
//! Variables and tolerances address any numeric scene parameter by JSON pointer, e.g.
//! `/elements/@L2/position/0` (`@id` is resolved to the element's index) or
//! `/elements/3/kind/radius1_mm`. Every evaluation is a full simulation of the modified scene
//! with wave optics and display output disabled and a fixed seed, so the merit function is a
//! deterministic function of the variables (common random numbers) and Monte-Carlo noise does
//! not mislead the optimiser. Beam-quality goals (radius, divergence, waist) come from the
//! second-moment caustic and are noise-free; detector goals come from the ray trace.

use crate::gaussian::{Caustic, SurfaceBeam};
use crate::math::Rng;
use crate::results::SimResult;
use crate::scene::Scene;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Instant;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Variable {
    pub path: String,
    pub min: f64,
    pub max: f64,
    #[serde(default)]
    pub label: String,
}

/// Quantity a goal looks at.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "quantity", rename_all = "snake_case")]
pub enum Quantity {
    /// Fraction of the launched power on a detector.
    DetectorFraction { detector: String },
    /// Second-moment 1/e² radius (geometric mean of x/y) on a detector, mm.
    DetectorRadius { detector: String },
    /// Centroid offset on a detector (axis 0 = x, 1 = y), mm.
    DetectorCentroid { detector: String, axis: usize },
    /// Caustic 1/e² beam radius (geometric mean) just after the element, mm.
    BeamRadius { element: String, #[serde(default)] source: Option<String> },
    /// Far-field 1/e² half-angle divergence after the element, mrad.
    Divergence { element: String, #[serde(default)] source: Option<String> },
    /// 1/e² radius of the (real or virtual) waist of the beam leaving the element, mm.
    WaistRadius { element: String, #[serde(default)] source: Option<String> },
    /// Distance from the element's last surface to that waist (negative = virtual), mm.
    WaistDistance { element: String, #[serde(default)] source: Option<String> },
    /// Fraction of the launched power absorbed by an element.
    AbsorbedFraction { element: String },
    /// Efficiency of the frequency conversion in a crystal.
    ConversionEfficiency { element: String },
}

/// One merit term. Residual r = (v − value)/scale for "target", max(0, v − value)/scale for
/// "at_most", max(0, value − v)/scale for "at_least", v/scale for "minimize" and −v/scale for
/// "maximize" (the last two are linear and unbounded; use them only with other goals bounded).
/// Merit = Σ weight·r² (r for minimize / maximize). A goal "passes" when |r| ≤ 1.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Goal {
    #[serde(flatten)]
    pub q: Quantity,
    #[serde(default = "target")]
    pub mode: String,
    #[serde(default)]
    pub value: f64,
    /// Residual scale (tolerance); default: max(|value|, 1e-3) or |nominal| for minimize/maximize.
    #[serde(default)]
    pub scale: Option<f64>,
    #[serde(default = "one")]
    pub weight: f64,
    #[serde(default)]
    pub label: String,
}

fn target() -> String {
    "target".into()
}
fn one() -> f64 {
    1.0
}

#[derive(Clone, Debug, Serialize)]
pub struct GoalValue {
    pub label: String,
    pub value: f64,
    pub residual: f64,
    pub pass: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Evaluation {
    pub merit: f64,
    pub goals: Vec<GoalValue>,
    pub error: Option<String>,
}

pub fn goal_label(g: &Goal) -> String {
    if !g.label.is_empty() {
        return g.label.clone();
    }
    match &g.q {
        Quantity::DetectorFraction { detector } => format!("power on {detector}"),
        Quantity::DetectorRadius { detector } => format!("radius on {detector} (mm)"),
        Quantity::DetectorCentroid { detector, axis } => format!("centroid {} on {detector} (mm)", if *axis == 0 { "x" } else { "y" }),
        Quantity::BeamRadius { element, .. } => format!("beam radius after {element} (mm)"),
        Quantity::Divergence { element, .. } => format!("divergence after {element} (mrad)"),
        Quantity::WaistRadius { element, .. } => format!("waist radius after {element} (mm)"),
        Quantity::WaistDistance { element, .. } => format!("waist distance after {element} (mm)"),
        Quantity::AbsorbedFraction { element } => format!("absorbed in {element}"),
        Quantity::ConversionEfficiency { element } => format!("conversion efficiency {element}"),
    }
}

/// Resolve `@id` path segments to element indices and return a standard JSON pointer.
pub fn resolve_path(scene: &Value, path: &str) -> Result<String, String> {
    let mut out = String::new();
    for seg in path.trim_start_matches('/').split('/') {
        out.push('/');
        if let Some(id) = seg.strip_prefix('@') {
            let els = scene.get("elements").and_then(|e| e.as_array()).ok_or("scene has no elements")?;
            let i = els.iter().position(|e| e.get("id").and_then(|x| x.as_str()) == Some(id)).ok_or(format!("no element with id '{id}'"))?;
            out.push_str(&i.to_string());
        } else {
            out.push_str(seg);
        }
    }
    Ok(out)
}

pub fn get_value(scene: &Value, path: &str) -> Result<f64, String> {
    let p = resolve_path(scene, path)?;
    scene.pointer(&p).and_then(|v| v.as_f64()).ok_or(format!("'{path}' is not a number in the scene"))
}

fn set_value(scene: &mut Value, path: &str, x: f64) -> Result<(), String> {
    let p = resolve_path(scene, path)?;
    let v = scene.pointer_mut(&p).ok_or(format!("'{path}' does not exist in the scene"))?;
    *v = serde_json::json!(x);
    Ok(())
}

/// Scene settings used for design evaluations: no wave optics, no display output.
fn eval_scene(base: &Value, rays: Option<usize>) -> Result<Value, String> {
    let mut s = base.clone();
    let set = |s: &mut Value, k: &str, v: Value| {
        if let Some(o) = s.get_mut("settings").and_then(|x| x.as_object_mut()) {
            o.insert(k.into(), v);
        }
    };
    if s.get("settings").is_none() {
        s.as_object_mut().ok_or("scene is not an object")?.insert("settings".into(), serde_json::json!({}));
    }
    set(&mut s, "record_rays", serde_json::json!(0));
    set(&mut s, "max_display_segments", serde_json::json!(0));
    set(&mut s, "max_seconds", serde_json::json!(0));
    if let Some(r) = rays {
        set(&mut s, "rays_per_source", serde_json::json!(r));
    }
    if let Some(w) = s.get_mut("settings").and_then(|x| x.get_mut("wave")).and_then(|x| x.as_object_mut()) {
        w.insert("enabled".into(), serde_json::json!(false));
    } else {
        set(&mut s, "wave", serde_json::json!({"enabled": false}));
    }
    Ok(s)
}

fn caustic_for<'a>(r: &'a SimResult, source: &Option<String>, element: &str) -> Option<(&'a Caustic, &'a SurfaceBeam)> {
    r.caustics
        .iter()
        .filter(|c| source.as_ref().is_none_or(|s| *s == c.source_id))
        .filter_map(|c| c.surfaces.iter().rev().find(|s| s.element_id == element).map(|s| (c, s)))
        .max_by(|a, b| a.1.power_in.partial_cmp(&b.1.power_in).unwrap())
}

/// Refractive index of the medium the beam is in just after path length `s`.
fn medium_index(scene: &Scene, c: &Caustic, s: f64) -> f64 {
    let name = c.samples.iter().find(|x| x.s > s + 1e-9).map(|x| x.medium.clone()).unwrap_or_else(|| scene.ambient.clone());
    crate::material::catalog()
        .into_iter()
        .chain(scene.materials.iter().cloned())
        .rev()
        .find(|m| m.name == name)
        .map(|m| m.index(c.wavelength_nm * 1e-3).re)
        .unwrap_or(1.0)
}

/// Second-moment beam parameters of a surface beam: (radius, divergence half-angle rad,
/// waist radius, waist distance), geometric mean over the two transverse axes.
fn beam_params(sb: &SurfaceBeam, n: f64) -> [f64; 4] {
    let mut out = [[0.0; 2]; 4];
    for ax in 0..2 {
        let v = &sb.v;
        let (sxx, sxu, suu) = (v[ax][ax], v[ax][ax + 2], v[ax + 2][ax + 2].max(1e-30));
        out[0][ax] = 2.0 * sxx.max(0.0).sqrt();
        out[1][ax] = 2.0 * suu.sqrt() / n;
        out[2][ax] = 2.0 * (sxx - sxu * sxu / suu).max(0.0).sqrt();
        out[3][ax] = -n * sxu / suu;
    }
    let gm = |p: [f64; 2]| (p[0].abs() * p[1].abs()).sqrt();
    [gm(out[0]), gm(out[1]), gm(out[2]), 0.5 * (out[3][0] + out[3][1])]
}

pub fn quantity(q: &Quantity, scene: &Scene, r: &SimResult) -> Result<f64, String> {
    let det = |id: &str| r.detectors.iter().find(|d| d.id == id).ok_or(format!("no detector '{id}' (or it is disabled)"));
    let beam = |element: &str, source: &Option<String>, k: usize| -> Result<f64, String> {
        let (c, sb) = caustic_for(r, source, element).ok_or(format!("no laser beam reaches '{element}'"))?;
        let n = medium_index(scene, c, sb.s);
        Ok(beam_params(sb, n)[k])
    };
    Ok(match q {
        Quantity::DetectorFraction { detector } => det(detector)?.fraction,
        Quantity::DetectorRadius { detector } => {
            let d = det(detector)?;
            if d.hits == 0 {
                return Err(format!("nothing hits '{detector}'"));
            }
            (d.w_2sigma_mm[0] * d.w_2sigma_mm[1]).sqrt()
        }
        Quantity::DetectorCentroid { detector, axis } => det(detector)?.centroid_mm[(*axis).min(1)],
        Quantity::BeamRadius { element, source } => beam(element, source, 0)?,
        Quantity::Divergence { element, source } => beam(element, source, 1)? * 1e3,
        Quantity::WaistRadius { element, source } => beam(element, source, 2)?,
        Quantity::WaistDistance { element, source } => beam(element, source, 3)?,
        Quantity::AbsorbedFraction { element } => r.elements.iter().find(|e| e.id == *element).ok_or(format!("no element '{element}'"))?.absorbed_fraction,
        Quantity::ConversionEfficiency { element } => r.conversions.iter().find(|c| c.crystal_id == *element).map(|c| c.efficiency).unwrap_or(0.0),
    })
}

fn residual(g: &Goal, v: f64, nominal: Option<f64>) -> f64 {
    let sc = g.scale.filter(|s| *s > 0.0).unwrap_or_else(|| match g.mode.as_str() {
        "minimize" | "maximize" => nominal.map(|x| x.abs()).filter(|x| *x > 0.0).unwrap_or(1.0),
        _ => g.value.abs().max(1e-3),
    });
    match g.mode.as_str() {
        "at_most" => (v - g.value).max(0.0) / sc,
        "at_least" => (g.value - v).max(0.0) / sc,
        "minimize" => v / sc,
        "maximize" => -v / sc,
        _ => (v - g.value) / sc,
    }
}

const FAIL_MERIT: f64 = 1e6;

/// Number of design evaluations finished since the process started (progress display).
pub static EVALUATIONS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Evaluate goals on a scene given as JSON.
pub fn evaluate(scene_v: &Value, goals: &[Goal], nominal: &[Option<f64>], cancel: &(dyn Fn() -> bool + Sync)) -> Evaluation {
    let fail = |e: String| Evaluation { merit: FAIL_MERIT, goals: vec![], error: Some(e) };
    let scene: Scene = match serde_json::from_value(scene_v.clone()) {
        Ok(s) => s,
        Err(e) => return fail(format!("invalid scene: {e}")),
    };
    let r = crate::results::simulate_cancellable(&scene, cancel);
    EVALUATIONS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let r = match r {
        Ok(r) => r,
        Err(e) => return fail(e),
    };
    let mut merit = 0.0;
    let mut out = vec![];
    for (i, g) in goals.iter().enumerate() {
        match quantity(&g.q, &scene, &r) {
            Ok(v) => {
                let res = residual(g, v, nominal.get(i).copied().flatten());
                let lin = matches!(g.mode.as_str(), "minimize" | "maximize");
                merit += g.weight * if lin { res } else { res * res };
                out.push(GoalValue { label: goal_label(g), value: v, residual: res, pass: res.abs() <= 1.0 || (lin && res <= 1.0) });
            }
            Err(e) => {
                merit += g.weight * 1e4;
                out.push(GoalValue { label: format!("{} — {e}", goal_label(g)), value: f64::NAN, residual: f64::NAN, pass: false });
            }
        }
    }
    Evaluation { merit, goals: out, error: None }
}

// ------------------------------------------------------------------ optimisation

#[derive(Clone, Debug, Deserialize)]
pub struct OptimizeRequest {
    pub scene: Value,
    pub variables: Vec<Variable>,
    pub goals: Vec<Goal>,
    #[serde(default = "default_evals")]
    pub max_evaluations: usize,
    /// Rays per source during the optimisation (None = scene setting).
    #[serde(default)]
    pub rays: Option<usize>,
    /// Initial simplex step as a fraction of each variable's range.
    #[serde(default = "default_step")]
    pub initial_step: f64,
    #[serde(default = "default_secs")]
    pub max_seconds: f64,
}

fn default_evals() -> usize {
    200
}
fn default_step() -> f64 {
    0.15
}
fn default_secs() -> f64 {
    300.0
}

#[derive(Clone, Debug, Serialize)]
pub struct OptimizeResult {
    pub variables: Vec<(String, f64, f64)>, // (path, start, best)
    pub start: Evaluation,
    pub best: Evaluation,
    pub history: Vec<f64>,
    pub evaluations: usize,
    pub stopped: String,
    /// The optimised scene (original settings preserved).
    pub scene: Value,
}

pub fn optimize(req: &OptimizeRequest, cancel: &(dyn Fn() -> bool + Sync)) -> Result<OptimizeResult, String> {
    let t0 = Instant::now();
    let nv = req.variables.len();
    if nv == 0 {
        return Err("no variables".into());
    }
    if req.goals.is_empty() {
        return Err("no goals".into());
    }
    let base = eval_scene(&req.scene, req.rays)?;
    let x0: Vec<f64> = req.variables.iter().map(|v| get_value(&req.scene, &v.path)).collect::<Result<_, _>>()?;
    for v in &req.variables {
        if !(v.max > v.min) {
            return Err(format!("variable '{}': max must exceed min", v.path));
        }
    }
    let to_x = |u: &[f64]| -> Vec<f64> { req.variables.iter().zip(u).map(|(v, &t)| v.min + t.clamp(0.0, 1.0) * (v.max - v.min)).collect() };
    let u0: Vec<f64> = req.variables.iter().zip(&x0).map(|(v, &x)| ((x - v.min) / (v.max - v.min)).clamp(0.0, 1.0)).collect();

    // nominal goal values (scales of minimize/maximize goals)
    let mut nominal: Vec<Option<f64>> = vec![None; req.goals.len()];
    let start = {
        let mut s = base.clone();
        for (v, &x) in req.variables.iter().zip(&to_x(&u0)) {
            set_value(&mut s, &v.path, x)?;
        }
        let e = evaluate(&s, &req.goals, &nominal, cancel);
        if let Some(err) = &e.error {
            return Err(format!("start point: {err}"));
        }
        nominal = e.goals.iter().map(|g| g.value.is_finite().then_some(g.value)).collect();
        evaluate(&s, &req.goals, &nominal, cancel)
    };
    let mut history = vec![start.merit];
    let mut evals = 1usize;
    let mut stopped = String::from("converged");
    let f = |u: &[f64], evals: &mut usize| -> f64 {
        *evals += 1;
        let mut s = base.clone();
        for (v, &x) in req.variables.iter().zip(&to_x(u)) {
            let _ = set_value(&mut s, &v.path, x);
        }
        // penalty for leaving the box (the variables themselves are clamped)
        let out: f64 = u.iter().map(|&t| (t - t.clamp(0.0, 1.0)).powi(2)).sum();
        evaluate(&s, &req.goals, &nominal, cancel).merit + 1e3 * out
    };

    // bounded Nelder–Mead (Lagarias et al. 1998 coefficients)
    let mut simplex: Vec<(Vec<f64>, f64)> = vec![(u0.clone(), start.merit)];
    for i in 0..nv {
        let mut u = u0.clone();
        let step = req.initial_step.clamp(1e-4, 0.5);
        u[i] = if u[i] + step <= 1.0 { u[i] + step } else { u[i] - step };
        let fu = f(&u, &mut evals);
        simplex.push((u, fu));
    }
    loop {
        simplex.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
        history.push(simplex[0].1);
        if cancel() {
            stopped = "stopped".into();
            break;
        }
        if evals >= req.max_evaluations {
            stopped = "evaluation limit".into();
            break;
        }
        if t0.elapsed().as_secs_f64() > req.max_seconds {
            stopped = "time limit".into();
            break;
        }
        let spread_f = simplex[nv].1 - simplex[0].1;
        let spread_x = simplex.iter().skip(1).map(|(u, _)| u.iter().zip(&simplex[0].0).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max)).fold(0.0, f64::max);
        if spread_x < 1e-5 || spread_f.abs() <= 1e-10 * (1.0 + simplex[0].1.abs()) && spread_x < 1e-3 {
            break;
        }
        let cen: Vec<f64> = (0..nv).map(|j| simplex[..nv].iter().map(|p| p.0[j]).sum::<f64>() / nv as f64).collect();
        let worst = simplex[nv].clone();
        let pt = |t: f64| -> Vec<f64> { cen.iter().zip(&worst.0).map(|(c, w)| c + t * (c - w)).collect() };
        let xr = pt(1.0);
        let fr = f(&xr, &mut evals);
        if fr < simplex[0].1 {
            let xe = pt(2.0);
            let fe = f(&xe, &mut evals);
            simplex[nv] = if fe < fr { (xe, fe) } else { (xr, fr) };
        } else if fr < simplex[nv - 1].1 {
            simplex[nv] = (xr, fr);
        } else {
            let (xc, fc) = if fr < worst.1 {
                let x = pt(0.5);
                let fx = f(&x, &mut evals);
                (x, fx)
            } else {
                let x = pt(-0.5);
                let fx = f(&x, &mut evals);
                (x, fx)
            };
            if fc < fr.min(worst.1) {
                simplex[nv] = (xc, fc);
            } else {
                // shrink towards the best vertex
                let b = simplex[0].0.clone();
                for p in simplex.iter_mut().skip(1) {
                    p.0 = p.0.iter().zip(&b).map(|(x, y)| y + 0.5 * (x - y)).collect();
                    p.1 = f(&p.0, &mut evals);
                }
            }
        }
    }
    simplex.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
    let xb = to_x(&simplex[0].0);
    let mut sb = base.clone();
    let mut out_scene = req.scene.clone();
    for (v, &x) in req.variables.iter().zip(&xb) {
        set_value(&mut sb, &v.path, x)?;
        set_value(&mut out_scene, &v.path, x)?;
    }
    let best = if simplex[0].1 <= start.merit { evaluate(&sb, &req.goals, &nominal, &|| false) } else { start.clone() };
    let (xb, out_scene) = if simplex[0].1 <= start.merit { (xb, out_scene) } else { (x0.clone(), req.scene.clone()) };
    Ok(OptimizeResult {
        variables: req.variables.iter().zip(x0.iter().zip(&xb)).map(|(v, (a, b))| (v.path.clone(), *a, *b)).collect(),
        start,
        best,
        history,
        evaluations: evals,
        stopped,
        scene: out_scene,
    })
}

// ------------------------------------------------------------------ tolerancing

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Tolerance {
    pub path: String,
    /// Half-width (uniform) or standard deviation (normal) of the perturbation.
    pub delta: f64,
    #[serde(default = "uniform")]
    pub distribution: String,
    #[serde(default)]
    pub label: String,
}

fn uniform() -> String {
    "uniform".into()
}

#[derive(Clone, Debug, Deserialize)]
pub struct ToleranceRequest {
    pub scene: Value,
    pub tolerances: Vec<Tolerance>,
    pub goals: Vec<Goal>,
    #[serde(default = "default_trials")]
    pub trials: usize,
    #[serde(default)]
    pub rays: Option<usize>,
    #[serde(default)]
    pub seed: u64,
    #[serde(default = "default_secs")]
    pub max_seconds: f64,
}

fn default_trials() -> usize {
    100
}

#[derive(Clone, Debug, Serialize)]
pub struct Sensitivity {
    pub path: String,
    pub label: String,
    pub delta: f64,
    /// Goal values at −delta and +delta.
    pub minus: Vec<f64>,
    pub plus: Vec<f64>,
    /// Merit change (max of ±) relative to nominal.
    pub d_merit: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct GoalStats {
    pub label: String,
    pub nominal: f64,
    pub mean: f64,
    pub std: f64,
    pub p5: f64,
    pub p50: f64,
    pub p95: f64,
    pub yield_fraction: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ToleranceResult {
    pub nominal: Evaluation,
    pub sensitivities: Vec<Sensitivity>,
    pub stats: Vec<GoalStats>,
    /// Fraction of trials passing every goal.
    pub yield_fraction: f64,
    /// Goal values per completed trial.
    pub trials: Vec<Vec<f64>>,
    pub stopped: String,
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    let x = p * (sorted.len() - 1) as f64;
    let (i, t) = (x.floor() as usize, x.fract());
    sorted[i] * (1.0 - t) + sorted[(i + 1).min(sorted.len() - 1)] * t
}

pub fn tolerance(req: &ToleranceRequest, cancel: &(dyn Fn() -> bool + Sync)) -> Result<ToleranceResult, String> {
    let t0 = Instant::now();
    let base = eval_scene(&req.scene, req.rays)?;
    let x0: Vec<f64> = req.tolerances.iter().map(|t| get_value(&req.scene, &t.path)).collect::<Result<_, _>>()?;
    let pre = evaluate(&base, &req.goals, &[], cancel);
    if let Some(e) = &pre.error {
        return Err(format!("nominal: {e}"));
    }
    let nominal_v: Vec<Option<f64>> = pre.goals.iter().map(|g| g.value.is_finite().then_some(g.value)).collect();
    let nominal = evaluate(&base, &req.goals, &nominal_v, cancel);
    let run = |deltas: &[f64]| -> Evaluation {
        let mut s = base.clone();
        for ((t, &x), &d) in req.tolerances.iter().zip(&x0).zip(deltas) {
            let _ = set_value(&mut s, &t.path, x + d);
        }
        evaluate(&s, &req.goals, &nominal_v, cancel)
    };
    let mut stopped = String::from("complete");
    let over = |t0: &Instant| cancel() || t0.elapsed().as_secs_f64() > req.max_seconds;
    let mut sens = vec![];
    for (i, t) in req.tolerances.iter().enumerate() {
        if over(&t0) {
            stopped = if cancel() { "stopped" } else { "time limit" }.into();
            break;
        }
        let mut d = vec![0.0; req.tolerances.len()];
        d[i] = -t.delta;
        let m = run(&d);
        d[i] = t.delta;
        let p = run(&d);
        let vals = |e: &Evaluation| -> Vec<f64> { if e.goals.is_empty() { vec![f64::NAN; req.goals.len()] } else { e.goals.iter().map(|g| g.value).collect() } };
        sens.push(Sensitivity {
            path: t.path.clone(),
            label: if t.label.is_empty() { t.path.clone() } else { t.label.clone() },
            delta: t.delta,
            minus: vals(&m),
            plus: vals(&p),
            d_merit: (m.merit - nominal.merit).max(p.merit - nominal.merit),
        });
    }
    sens.sort_by(|a, b| b.d_merit.partial_cmp(&a.d_merit).unwrap_or(std::cmp::Ordering::Equal));
    let mut rng = Rng::new(req.seed ^ 0x7011_E2A9, 17);
    let mut trials: Vec<Vec<f64>> = vec![];
    let mut passes: Vec<Vec<bool>> = vec![];
    for _ in 0..req.trials {
        if stopped != "complete" || over(&t0) {
            if stopped == "complete" {
                stopped = if cancel() { "stopped" } else { "time limit" }.into();
            }
            break;
        }
        let d: Vec<f64> = req
            .tolerances
            .iter()
            .map(|t| if t.distribution == "normal" { t.delta * rng.normal() } else { t.delta * (2.0 * rng.uniform() - 1.0) })
            .collect();
        let e = run(&d);
        if cancel() {
            stopped = "stopped".into();
            break;
        }
        if e.goals.is_empty() {
            trials.push(vec![f64::NAN; req.goals.len()]);
            passes.push(vec![false; req.goals.len()]);
        } else {
            trials.push(e.goals.iter().map(|g| g.value).collect());
            passes.push(e.goals.iter().map(|g| g.pass).collect());
        }
    }
    let n = trials.len().max(1) as f64;
    let stats = req
        .goals
        .iter()
        .enumerate()
        .map(|(j, g)| {
            let mut v: Vec<f64> = trials.iter().map(|t| t[j]).filter(|x| x.is_finite()).collect();
            v.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let mean = v.iter().sum::<f64>() / v.len().max(1) as f64;
            let std = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (v.len().max(2) - 1) as f64).sqrt();
            GoalStats {
                label: goal_label(g),
                nominal: nominal.goals.get(j).map(|x| x.value).unwrap_or(f64::NAN),
                mean,
                std,
                p5: percentile(&v, 0.05),
                p50: percentile(&v, 0.5),
                p95: percentile(&v, 0.95),
                yield_fraction: passes.iter().filter(|p| p[j]).count() as f64 / n,
            }
        })
        .collect();
    let yield_fraction = passes.iter().filter(|p| p.iter().all(|x| *x)).count() as f64 / n;
    Ok(ToleranceResult { nominal, sensitivities: sens, stats, yield_fraction, trials, stopped })
}
