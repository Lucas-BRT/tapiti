//! The Tapiti model (`docs/model.md`) as a Rust crate compiled to WebAssembly: rooms of any shape,
//! continuous doors, octilinear corridors (I, L, Z/U, W, T, X), leaf chambers, progression,
//! multi-floor campaigns, 3D meshes, multi-format exporters, validator, and graph measures.

use serde::Serialize;
use tapiti_core::{campaign, clock, generate, metrics, par, params, stage};
use tapiti_mesh::{MeshOptions, build_floor_mesh, export_glb as mesh_glb, export_obj as mesh_obj};
use tapiti_render::{
    PngOptions, Style, Theme, TileOptions, floor_export_json, floor_ldtk, floor_png, floor_svg,
    floor_tiled_tmj,
};
use wasm_bindgen::prelude::*;

#[derive(Serialize)]
struct Answer<'a> {
    floor: &'a generate::Floor,
    violations: &'a [String],
    draws: u32,
    metrics: metrics::Metrics,
    /// Milliseconds the generation took inside the module (when the host gave a clock), for the page's panel.
    ms: f64,
    /// Milliseconds the metrics took after that.
    metrics_ms: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExploreCard {
    seed: u32,
    valid: bool,
    svg: String,
    rooms: usize,
    beta: i32,
    hops: Option<f64>,
    routes: Option<usize>,
    delta: f64,
}

fn parse_params(params_json: &str) -> Result<params::Params, JsError> {
    let p: params::Params =
        serde_json::from_str(params_json).map_err(|e| JsError::new(&format!("bad Λ: {e}")))?;
    p.validate()
        .map_err(|e| JsError::new(&format!("bad Λ: {e}")))?;
    Ok(p)
}

fn parse_theme(theme: &str) -> Theme {
    match theme {
        "light" => Theme::Light,
        "inherit" => Theme::Inherit,
        _ => Theme::Dark,
    }
}

/// Λ of a size (1 small, 2 medium, 3 large, 4 huge) as JSON.
///
/// # Panics
///
/// Panics only if `Params` serialization unexpectedly fails.
#[must_use]
#[expect(
    clippy::expect_used,
    reason = "Params serialization to JSON is infallible"
)]
#[wasm_bindgen]
pub fn default_params(size: u32) -> String {
    serde_json::to_string(&params::params_of_size(params::Size::of_index(
        size as usize,
    )))
    .expect("Params serialization to JSON is infallible")
}

/// Λ of a size with every shape, junction and connection option on (the landing page's showcase), as JSON.
///
/// # Panics
///
/// Panics only if `Params` serialization unexpectedly fails.
#[must_use]
#[expect(
    clippy::expect_used,
    reason = "Params serialization to JSON is infallible"
)]
#[wasm_bindgen]
pub fn rich_params(size: u32) -> String {
    serde_json::to_string(&params::rich_of_size(params::Size::of_index(size as usize)))
        .expect("Params serialization to JSON is infallible")
}

/// Lists all built-in creative presets as JSON.
///
/// # Panics
///
/// Panics only if preset metadata serialization unexpectedly fails.
#[must_use]
#[expect(
    clippy::expect_used,
    reason = "Preset slice serialization to JSON is infallible"
)]
#[wasm_bindgen]
pub fn presets_json() -> String {
    serde_json::to_string(tapiti_schema::presets())
        .expect("Preset slice serialization to JSON is infallible")
}

/// Returns the Λ JSON for a named creative preset at `size` (1..=4).
///
/// # Errors
///
/// Returns [`JsError`] if `slug` is unknown or serialization fails.
#[wasm_bindgen]
pub fn preset_params(slug: &str, size: u32) -> Result<String, JsError> {
    let p = tapiti_schema::preset_params(slug, params::Size::of_index(size as usize))
        .ok_or_else(|| JsError::new(&format!("unknown preset: {slug}")))?;
    serde_json::to_string(&p).map_err(|e| JsError::new(&e.to_string()))
}

/// A valid stage for `seed` and the Λ in `params_json`, as JSON: `{ floor, violations, draws, metrics, ms, metrics_ms }`.
///
/// # Errors
///
/// Returns a [`JsError`] if `params_json` is not valid Λ JSON or serialization fails.
#[wasm_bindgen]
pub fn stage_json(seed: u32, params_json: &str) -> Result<String, JsError> {
    let p = parse_params(params_json)?;
    let t0 = clock::now_ms();
    let s = stage::stage(seed, &p, 8);
    let t1 = clock::now_ms();
    let m = metrics::metrics_of(&s.d);
    let metrics_ms = clock::now_ms() - t1;
    let ms = t1 - t0;
    serde_json::to_string(&Answer {
        floor: &s.d,
        violations: &s.violations,
        draws: s.draws,
        metrics: m,
        ms,
        metrics_ms,
    })
    .map_err(|e| JsError::new(&e.to_string()))
}

/// Generates a linked multi-floor campaign (`params.campaign.floors`) as JSON.
///
/// # Errors
///
/// Returns [`JsError`] if `params_json` is invalid or serialization fails.
#[wasm_bindgen]
pub fn campaign_json(seed: u32, params_json: &str) -> Result<String, JsError> {
    let p = parse_params(params_json)?;
    let c = campaign::generate_campaign(seed, &p, 8);
    serde_json::to_string(&c).map_err(|e| JsError::new(&e.to_string()))
}

/// Builds the deterministic 3D [`tapiti_mesh::FloorMesh`] for `seed` and Λ as JSON.
///
/// # Errors
///
/// Returns [`JsError`] if `params_json` is invalid or serialization fails.
#[wasm_bindgen]
pub fn mesh_json(seed: u32, params_json: &str) -> Result<String, JsError> {
    let p = parse_params(params_json)?;
    let s = stage::stage(seed, &p, 8);
    let mesh = build_floor_mesh(&s.d, &MeshOptions::default());
    serde_json::to_string(&mesh).map_err(|e| JsError::new(&e.to_string()))
}

/// Exports the floor as a standalone SVG document.
///
/// # Errors
///
/// Returns [`JsError`] if `params_json` is invalid.
#[wasm_bindgen]
pub fn export_svg(
    seed: u32,
    params_json: &str,
    theme: &str,
    grid: bool,
    labels: bool,
) -> Result<String, JsError> {
    let p = parse_params(params_json)?;
    let s = stage::stage(seed, &p, 8);
    let style = Style {
        theme: parse_theme(theme),
        grid,
        labels,
        ..Style::default()
    };
    Ok(floor_svg(&s.d, &style))
}

/// Exports the floor as deterministic RGBA PNG bytes.
///
/// # Errors
///
/// Returns [`JsError`] if `params_json` is invalid or PNG encoding fails.
#[wasm_bindgen]
pub fn export_png(
    seed: u32,
    params_json: &str,
    theme: &str,
    width: u32,
) -> Result<Vec<u8>, JsError> {
    let p = parse_params(params_json)?;
    let s = stage::stage(seed, &p, 8);
    let style = Style {
        theme: parse_theme(theme),
        grid: true,
        ..Style::default()
    };
    floor_png(
        &s.d,
        &style,
        &PngOptions {
            width,
            supersample: 2,
        },
    )
    .map_err(|e| JsError::new(&e.to_string()))
}

/// Exports the floor's 3D mesh as a binary `glTF` 2.0 (`.glb`) buffer.
///
/// # Errors
///
/// Returns [`JsError`] if `params_json` is invalid or GLB encoding fails.
#[wasm_bindgen]
pub fn export_glb(seed: u32, params_json: &str) -> Result<Vec<u8>, JsError> {
    let p = parse_params(params_json)?;
    let s = stage::stage(seed, &p, 8);
    let mesh = build_floor_mesh(&s.d, &MeshOptions::default());
    mesh_glb(&mesh).map_err(|e| JsError::new(&e.to_string()))
}

/// Exports the floor's 3D mesh as a Wavefront `.obj` string.
///
/// # Errors
///
/// Returns [`JsError`] if `params_json` is invalid.
#[wasm_bindgen]
pub fn export_obj(seed: u32, params_json: &str) -> Result<String, JsError> {
    let p = parse_params(params_json)?;
    let s = stage::stage(seed, &p, 8);
    let mesh = build_floor_mesh(&s.d, &MeshOptions::default());
    Ok(mesh_obj(&mesh))
}

/// Exports a versioned `FloorExportV1` JSON document containing geometry, metrics, and validation.
///
/// # Errors
///
/// Returns [`JsError`] if `params_json` is invalid or JSON serialization fails.
#[wasm_bindgen]
pub fn export_floor_json(seed: u32, params_json: &str) -> Result<String, JsError> {
    let p = parse_params(params_json)?;
    let s = stage::stage(seed, &p, 8);
    let m = metrics::metrics_of(&s.d);
    floor_export_json(&s.d, &m, &s.violations).map_err(|e| JsError::new(&e.to_string()))
}

/// Exports the floor as a Tiled `.tmj` JSON map.
///
/// # Errors
///
/// Returns [`JsError`] if `params_json` or `tile_size` is invalid.
#[wasm_bindgen]
pub fn export_tiled(seed: u32, params_json: &str, tile_size: f64) -> Result<String, JsError> {
    let p = parse_params(params_json)?;
    let s = stage::stage(seed, &p, 8);
    floor_tiled_tmj(
        &s.d,
        &TileOptions {
            tile_size,
            ..TileOptions::default()
        },
    )
    .map_err(|e| JsError::new(&e.to_string()))
}

/// Exports the floor as an `LDtk` project JSON file.
///
/// # Errors
///
/// Returns [`JsError`] if `params_json` or `tile_size` is invalid.
#[wasm_bindgen]
pub fn export_ldtk(seed: u32, params_json: &str, tile_size: f64) -> Result<String, JsError> {
    let p = parse_params(params_json)?;
    let s = stage::stage(seed, &p, 8);
    floor_ldtk(
        &s.d,
        &TileOptions {
            tile_size,
            ..TileOptions::default()
        },
    )
    .map_err(|e| JsError::new(&e.to_string()))
}

/// Generates a contact-sheet batch of `count` seeds (`from..from+count`) with SVG thumbnails and key metrics.
///
/// # Errors
///
/// Returns [`JsError`] if `params_json` is invalid or serialization fails.
#[wasm_bindgen]
pub fn explore_batch(params_json: &str, from: u32, count: u32) -> Result<String, JsError> {
    let p = parse_params(params_json)?;
    let capped = count.min(32);
    let style = Style {
        theme: Theme::Inherit,
        grid: false,
        labels: false,
        margin: 0.04,
        label: None,
    };
    let cards: Vec<ExploreCard> = (from..from.saturating_add(capped))
        .map(|seed| {
            let s = stage::stage(seed, &p, 4);
            let m = metrics::metrics_of(&s.d);
            ExploreCard {
                seed,
                valid: s.violations.is_empty(),
                svg: floor_svg(&s.d, &style),
                rooms: m.rooms + m.leaf_chambers,
                beta: m.beta,
                hops: m.hops_to_exit,
                routes: m.routes_to_exit,
                delta: m.delta,
            }
        })
        .collect();
    serde_json::to_string(&cards).map_err(|e| JsError::new(&e.to_string()))
}

#[derive(Serialize)]
struct ExploreFloorCard {
    seed: u32,
    valid: bool,
    floor: generate::Floor,
    metrics: metrics::Metrics,
}

/// Generates a Seed Explorer batch returning full `Floor` + `Metrics` JSON for the GPUI WASM canvas.
///
/// # Errors
///
/// Returns [`JsError`] if `params_json` is invalid or serialization fails.
#[wasm_bindgen]
pub fn explore_floors_json(params_json: &str, from: u32, count: u32) -> Result<String, JsError> {
    let p = parse_params(params_json)?;
    let capped = count.min(32);
    let cards: Vec<ExploreFloorCard> = (from..from.saturating_add(capped))
        .map(|seed| {
            let s = stage::stage(seed, &p, 4);
            let m = metrics::metrics_of(&s.d);
            ExploreFloorCard {
                seed,
                valid: s.violations.is_empty(),
                floor: s.d,
                metrics: m,
            }
        })
        .collect();
    serde_json::to_string(&cards).map_err(|e| JsError::new(&e.to_string()))
}

/// How many threads the module computes with (1 for the single-threaded build).
#[must_use]
#[wasm_bindgen]
pub fn threads() -> u32 {
    u32::try_from(par::threads()).unwrap_or(u32::MAX)
}

/// Times `count` stages of one size from `from..from + count`, returning `{ invalid, ms, threads }`.
///
/// The page's worker pool gives each worker a slice of the seeds (`apps/site/assets/lab/lab.js`);
/// natively the stages of a slice also split over rayon's threads.
#[must_use]
#[wasm_bindgen]
pub fn bench(size: u32, from: u32, count: u32) -> String {
    let p = params::params_of_size(params::Size::of_index(size as usize));
    let seeds: Vec<u32> = (from..from + count).collect();
    let t0 = clock::now_ms();
    let invalid: usize = par::pmap(&seeds, |seed| {
        usize::from(!stage::stage(*seed, &p, 8).violations.is_empty())
    })
    .iter()
    .sum();
    format!(
        "{{\"invalid\":{},\"ms\":{},\"threads\":{}}}",
        invalid,
        clock::now_ms() - t0,
        par::threads()
    )
}
