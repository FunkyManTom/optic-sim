//! Local HTTP server: JSON API around the engine + static hosting of the web UI.

mod coatings;

use axum::{
    Json, Router,
    http::StatusCode,
    routing::{get, post},
};
use engine::material::{self, Material};
use engine::scene::{Coating, Scene};
use engine::spectrum::Spectrum;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;
use tower_http::{compression::CompressionLayer, cors::CorsLayer, services::ServeDir};

type ApiResult = Result<Json<Value>, (StatusCode, String)>;

fn bad(e: impl ToString) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, e.to_string())
}

/// Per-client generation counters: every simulate request (and an explicit stop) supersedes the
/// same client's previous run, which then aborts at its next checkpoint instead of running on in
/// the background. Clients (browser tabs) identify themselves with an `x-client-id` header, so
/// two open tabs do not cancel each other's runs.
static NEXT_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
static CURRENT: std::sync::Mutex<Option<std::collections::HashMap<String, (u64, bool)>>> = std::sync::Mutex::new(None);

fn client_id(h: &axum::http::HeaderMap) -> String {
    h.get("x-client-id").and_then(|v| v.to_str().ok()).unwrap_or("default").chars().take(64).collect()
}
/// Start a new generation for `client` and return it.
fn begin(client: &str) -> u64 {
    let g = NEXT_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    CURRENT.lock().unwrap().get_or_insert_with(Default::default).insert(client.to_string(), (g, false));
    g
}
/// (still current, stopped by the user)
fn state(client: &str, gen_: u64) -> (bool, bool) {
    let m = CURRENT.lock().unwrap();
    match m.as_ref().and_then(|m| m.get(client)) {
        Some(&(g, stopped)) => (g == gen_ && !stopped, g == gen_ && stopped),
        None => (false, false),
    }
}

async fn simulate(headers: axum::http::HeaderMap, Json(scene): Json<Scene>) -> ApiResult {
    let client = client_id(&headers);
    let my_gen = begin(&client);
    let limit = if scene.settings.max_seconds > 0.0 { scene.settings.max_seconds } else { f64::INFINITY };
    let c2 = client.clone();
    let res = tokio::task::spawn_blocking(move || {
        let t0 = std::time::Instant::now();
        let r = engine::simulate_cancellable(&scene, &|| !state(&c2, my_gen).0 || t0.elapsed().as_secs_f64() > limit);
        (r, t0.elapsed().as_secs_f64())
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    match res {
        (Ok(r), _) => Ok(Json(serde_json::to_value(r).map_err(bad)?)),
        (Err(e), secs) if e == "cancelled" => {
            let (current, stopped) = state(&client, my_gen);
            if stopped {
                Err((StatusCode::CONFLICT, "stopped by user".into()))
            } else if !current {
                Err((StatusCode::CONFLICT, "superseded by a newer request".into()))
            } else {
                Err((
                    StatusCode::UNPROCESSABLE_ENTITY,
                    format!("Simulation stopped after {secs:.0} s (time limit {limit:.0} s, Settings → Time limit). Reduce rays per source, the wave grid or the number of coherent paths, or raise the limit."),
                ))
            }
        }
        (Err(e), _) => Err(bad(e)),
    }
}

/// Stop this client's running simulation (it aborts at its next checkpoint, typically within ms).
async fn stop(headers: axum::http::HeaderMap) -> Json<Value> {
    let client = client_id(&headers);
    let mut m = CURRENT.lock().unwrap();
    let e = m.get_or_insert_with(Default::default).entry(client).or_insert((0, false));
    e.1 = true;
    Json(json!({ "stopped": e.0 }))
}

/// Design runs (optimisation / tolerancing) have their own generation counter so that the
/// UI's live previews do not cancel them.
static DESIGN_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

async fn design_run<F>(f: F) -> ApiResult
where
    F: FnOnce(&(dyn Fn() -> bool + Sync)) -> Result<Value, String> + Send + 'static,
{
    use std::sync::atomic::Ordering;
    let my_gen = DESIGN_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    let r = tokio::task::spawn_blocking(move || f(&|| DESIGN_GEN.load(Ordering::Relaxed) != my_gen))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    r.map(Json).map_err(bad)
}

async fn optimize(Json(req): Json<engine::design::OptimizeRequest>) -> ApiResult {
    design_run(move |c| engine::design::optimize(&req, c).and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))).await
}

async fn tolerance(Json(req): Json<engine::design::ToleranceRequest>) -> ApiResult {
    design_run(move |c| engine::design::tolerance(&req, c).and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))).await
}

#[derive(Deserialize)]
struct PhaseMatchReq {
    material: String,
    process: String,
    lam1_nm: f64,
    #[serde(default)]
    lam2_nm: f64,
    #[serde(default = "ninety")]
    phi_deg: f64,
}

fn ninety() -> f64 {
    90.0
}

async fn phase_match(Json(r): Json<PhaseMatchReq>) -> ApiResult {
    let m = material::catalog().into_iter().find(|m| m.name == r.material).ok_or(bad(format!("unknown material '{}'", r.material)))?;
    if m.index_e(1.0).is_none() {
        return Err(bad(format!("{} is not birefringent", r.material)));
    }
    Ok(Json(serde_json::to_value(engine::nlo::phase_match(&m, &r.process, r.lam1_nm * 1e-3, r.lam2_nm * 1e-3, r.phi_deg)).map_err(bad)?))
}

async fn design_stop() -> Json<Value> {
    DESIGN_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    Json(json!({ "stopped": true }))
}

async fn design_progress() -> Json<Value> {
    Json(json!({ "evaluations": engine::design::EVALUATIONS.load(std::sync::atomic::Ordering::Relaxed) }))
}

async fn materials() -> Json<Value> {
    let list: Vec<Value> = material::catalog()
        .iter()
        .map(|m| {
            json!({ "name": m.name, "category": m.category, "source": m.source, "range_um": m.range_um,
                    "birefringent": m.is_birefringent(), "has_thermal": m.thermal.is_some() })
        })
        .collect();
    let thermal: Vec<Value> = material::thermal_catalog()
        .into_iter()
        .map(|(n, t, s)| json!({ "name": n, "thermal": t, "source": s }))
        .collect();
    Json(json!({ "optical": list, "thermal": thermal }))
}

#[derive(Deserialize)]
struct CurveReq {
    name: String,
    #[serde(default)]
    materials: Vec<Material>,
    min_nm: f64,
    max_nm: f64,
}

async fn material_curve(Json(r): Json<CurveReq>) -> ApiResult {
    let m = r
        .materials
        .iter()
        .find(|m| m.name.eq_ignore_ascii_case(&r.name))
        .cloned()
        .or_else(|| material::find(&r.name))
        .ok_or_else(|| bad("unknown material"))?;
    let rows: Vec<Value> = (0..400)
        .map(|i| {
            let wl = r.min_nm + (r.max_nm - r.min_nm) * i as f64 / 399.0;
            // catalogue convention (relative to air for glasses), as in datasheets
            let n = m.index_catalog(wl * 1e-3);
            let ne = m.extraordinary.as_ref().map(|d| d.index(wl * 1e-3).re);
            json!([wl, n.re, n.im, ne, m.alpha_per_mm(wl * 1e-3)])
        })
        .collect();
    Ok(Json(json!({ "rows": rows, "source": m.source, "range_um": m.range_um })))
}

#[derive(Deserialize)]
struct CoatingReq {
    coating: Coating,
    substrate: String,
    #[serde(default = "air")]
    ambient: String,
    #[serde(default)]
    materials: Vec<Material>,
    #[serde(default)]
    aoi_deg: f64,
    min_nm: f64,
    max_nm: f64,
}
fn air() -> String {
    "Air".into()
}

async fn coating_curve(Json(r): Json<CoatingReq>) -> ApiResult {
    let rows = engine::build::coating_curve(&r.materials, &r.ambient, &r.coating, &r.substrate, r.aoi_deg, r.min_nm, r.max_nm, 600).map_err(bad)?;
    Ok(Json(json!({ "rows": rows })))
}

async fn spectrum(Json(s): Json<Spectrum>) -> ApiResult {
    let (x, p) = s.tabulate(600);
    let mx = p.iter().cloned().fold(0.0, f64::max).max(1e-300);
    Ok(Json(json!({
        "wl_nm": x, "power": p.iter().map(|v| v / mx).collect::<Vec<_>>(),
        "mean_nm": s.mean_nm(), "coherence_length_mm": s.coherence_length_mm()
    })))
}

#[derive(Deserialize)]
struct ZmxReq {
    text: String,
    #[serde(default)]
    materials: Vec<Material>,
}

async fn import_zmx(Json(r): Json<ZmxReq>) -> ApiResult {
    let imp = engine::import::parse_zmx(&r.text, &r.materials).map_err(bad)?;
    Ok(Json(serde_json::to_value(imp).map_err(bad)?))
}

#[derive(Deserialize)]
struct TransReq {
    material: String,
    thickness_mm: f64,
    wl_nm: Vec<f64>,
    t: Vec<f64>,
    #[serde(default)]
    source: String,
    #[serde(default)]
    materials: Vec<Material>,
}

async fn import_transmission(Json(r): Json<TransReq>) -> ApiResult {
    let base = r
        .materials
        .iter()
        .find(|m| m.name.eq_ignore_ascii_case(&r.material))
        .cloned()
        .or_else(|| material::find(&r.material))
        .ok_or_else(|| bad(format!("unknown material '{}'", r.material)))?;
    let imp = engine::import::transmission_to_material(&base, r.thickness_mm, &r.wl_nm, &r.t, &r.source).map_err(bad)?;
    Ok(Json(serde_json::to_value(imp).map_err(bad)?))
}

#[derive(Deserialize)]
struct AgfReq {
    text: String,
    #[serde(default)]
    name: String,
}

async fn import_agf(Json(r): Json<AgfReq>) -> ApiResult {
    let imp = engine::import::parse_agf(&r.text, &r.name);
    if imp.materials.is_empty() {
        return Err(bad(format!("no usable glasses found{}", if imp.skipped.is_empty() { String::new() } else { format!(" ({} skipped: {})", imp.skipped.len(), imp.skipped.join(", ")) })));
    }
    Ok(Json(serde_json::to_value(imp).map_err(bad)?))
}

#[derive(Deserialize)]
struct MatReq {
    name: String,
    #[serde(default)]
    materials: Vec<Material>,
}

async fn material_full(Json(r): Json<MatReq>) -> ApiResult {
    let m = r.materials.iter().find(|m| m.name.eq_ignore_ascii_case(&r.name)).cloned().or_else(|| material::find(&r.name)).ok_or_else(|| bad("unknown material"))?;
    Ok(Json(serde_json::to_value(m).map_err(bad)?))
}

async fn coatings_list() -> Json<Value> {
    Json(coatings::status())
}

async fn coating_get(axum::extract::Path(id): axum::extract::Path<String>) -> ApiResult {
    let c = coatings::get(&id).ok_or_else(|| (StatusCode::NOT_FOUND, format!("coating '{id}' is not in the library")))?;
    Ok(Json(serde_json::to_value(c).map_err(bad)?))
}

async fn coatings_download() -> ApiResult {
    tokio::task::spawn_blocking(coatings::download_missing).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.map(Json).map_err(bad)
}

#[tokio::main]
async fn main() {
    coatings::scan();
    let port: u16 = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8787);
    let ui_dir: PathBuf = std::env::var("UI_DIR").map(PathBuf::from).unwrap_or_else(|_| {
        let here = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        here.join("../ui/dist")
    });
    let app = Router::new()
        .route("/api/simulate", post(simulate))
        .route("/api/stop", post(stop))
        .route("/api/optimize", post(optimize))
        .route("/api/phase_match", post(phase_match))
        .route("/api/tolerance", post(tolerance))
        .route("/api/design/stop", post(design_stop))
        .route("/api/design/progress", get(design_progress))
        .route("/api/materials", get(materials))
        .route("/api/material_curve", post(material_curve))
        .route("/api/coating_curve", post(coating_curve))
        .route("/api/spectrum", post(spectrum))
        .route("/api/import/zmx", post(import_zmx))
        .route("/api/material_full", post(material_full))
        .route("/api/import/agf", post(import_agf))
        .route("/api/import/transmission", post(import_transmission))
        .route("/api/coatings", get(coatings_list))
        .route("/api/coatings/download", post(coatings_download))
        .route("/api/coatings/{id}", get(coating_get))
        .fallback_service(ServeDir::new(&ui_dir))
        .layer(CorsLayer::permissive())
        // results are several MB of JSON: compress (zstd or gzip, whichever the client accepts)
        .layer(CompressionLayer::new())
        .layer(axum::extract::DefaultBodyLimit::max(64 * 1024 * 1024));
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    println!("optic_sim server on http://{addr}  (UI from {})", ui_dir.display());
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind");
    axum::serve(listener, app).await.unwrap();
}
