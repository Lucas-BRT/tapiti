//! Platform boundary between the shared GPUI workbench (`tapiti-ui`) and
//! the host runtime (`apps/desktop` native OS vs `apps/lab-web` browser + Web Worker).

use crate::history::FavoriteEntry;
use crate::permalink::PermalinkState;
use crate::zip_store::build_zip_store;
use std::sync::Arc;
use tapiti_core::campaign::Campaign;
use tapiti_core::generate::{Floor, GenerationEvent};
use tapiti_core::metrics::Metrics;
use tapiti_core::params::{Params, Size};
use tapiti_mesh::{
    FloorMesh, GlbOptions, MaterialBiome, MeshOptions, TextureResolution, build_floor_mesh,
    export_glb_with_options, export_obj,
};
use tapiti_render::{
    PngOptions, Style, Theme, TileOptions, floor_collision_grid, floor_dd2vtt, floor_export_json,
    floor_ldtk, floor_png, floor_svg, floor_tiled_tmj,
};

/// Where the wait for a map went, in ms: the floor is only shown once all three are done.
#[derive(Clone, Copy, Debug, Default)]
pub struct Timings {
    /// Every draw with its validation.
    pub generation: f64,
    pub metrics: f64,
    pub mesh: f64,
}

impl Timings {
    #[must_use]
    pub fn total(self) -> f64 {
        self.generation + self.metrics + self.mesh
    }
}

/// Runs `work` and returns its result with the milliseconds it took.
pub fn timed<T>(work: impl FnOnce() -> T) -> (T, f64) {
    let start = tapiti_core::clock::now_ms();
    let out = work();
    (out, tapiti_core::clock::now_ms() - start)
}

/// Result of a single floor or multi-floor campaign generation.
#[derive(Clone, Debug)]
pub struct GeneratedPayload {
    pub floor: Arc<Floor>,
    pub mesh: Arc<FloorMesh>,
    pub campaign: Option<Arc<Campaign>>,
    pub metrics: Metrics,
    pub violations: Vec<String>,
    pub draws: u32,
    pub timings: Timings,
    pub size: Size,
    pub seed: u32,
    pub phases: String,
}

/// One thumbnail entry inside the parallel Seed Explorer contact sheet.
#[derive(Clone, Debug)]
pub struct ExplorerCard {
    pub seed: u32,
    pub floor: Arc<Floor>,
    pub metrics: Metrics,
    pub valid: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BenchmarkKind {
    Forty,
    Batch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportKind {
    FloorJson,
    Svg,
    Png,
    Glb,
    Obj,
    Tiled,
    Ldtk,
    Dd2vtt,
    Grid,
    CampaignZip,
}

impl ExportKind {
    pub const ALL: [Self; 10] = [
        Self::FloorJson,
        Self::Svg,
        Self::Png,
        Self::Glb,
        Self::Obj,
        Self::Tiled,
        Self::Ldtk,
        Self::Dd2vtt,
        Self::Grid,
        Self::CampaignZip,
    ];

    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::FloorJson => "Floor JSON (.json)",
            Self::Svg => "SVG vector (.svg)",
            Self::Png => "PNG image (.png)",
            Self::Glb => "3D glTF meters (.glb)",
            Self::Obj => "3D Wavefront (.obj)",
            Self::Tiled => "Tiled map (.tmj)",
            Self::Ldtk => "LDtk project (.ldtk)",
            Self::Dd2vtt => "Universal VTT (.dd2vtt)",
            Self::Grid => "Collision grid (.json)",
            Self::CampaignZip => "Full campaign (.zip)",
        }
    }

    #[must_use]
    pub const fn file_suffix(self) -> &'static str {
        match self {
            Self::FloorJson => "floor.json",
            Self::Svg => "floor.svg",
            Self::Png => "floor.png",
            Self::Glb => "floor.glb",
            Self::Obj => "floor.obj",
            Self::Tiled => "floor.tmj",
            Self::Ldtk => "floor.ldtk",
            Self::Dd2vtt => "floor.dd2vtt",
            Self::Grid => "collision-grid.json",
            Self::CampaignZip => "campaign.zip",
        }
    }

    #[must_use]
    pub const fn mime(self) -> &'static str {
        match self {
            Self::FloorJson | Self::Tiled | Self::Ldtk | Self::Dd2vtt | Self::Grid => {
                "application/json"
            }
            Self::Svg => "image/svg+xml",
            Self::Png => "image/png",
            Self::Glb => "model/gltf-binary",
            Self::Obj => "text/plain",
            Self::CampaignZip => "application/zip",
        }
    }

    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::FloorJson | Self::Grid => "json",
            Self::Svg => "svg",
            Self::Png => "png",
            Self::Glb => "glb",
            Self::Obj => "obj",
            Self::Tiled => "tmj",
            Self::Ldtk => "ldtk",
            Self::Dd2vtt => "dd2vtt",
            Self::CampaignZip => "zip",
        }
    }
}

/// Serializes the active floor into one of the 8 supported export formats.
///
/// # Errors
/// Returns a human-readable error message when encoding fails.
pub fn export_bytes(
    map: &GeneratedPayload,
    grid: bool,
    labels: bool,
    dark: bool,
    biome: MaterialBiome,
    tex_resolution: TextureResolution,
    kind: ExportKind,
) -> Result<Vec<u8>, String> {
    let style = Style {
        theme: if dark { Theme::Dark } else { Theme::Light },
        grid,
        labels,
        ..Style::default()
    };
    match kind {
        ExportKind::FloorJson => floor_export_json(&map.floor, &map.metrics, &map.violations)
            .map(String::into_bytes)
            .map_err(|e| e.to_string()),
        ExportKind::Svg => Ok(floor_svg(&map.floor, &style).into_bytes()),
        ExportKind::Png => floor_png(
            &map.floor,
            &style,
            &PngOptions {
                width: 1600,
                supersample: 2,
            },
        )
        .map_err(|e| e.to_string()),
        ExportKind::Glb => {
            let meters_mesh = build_floor_mesh(&map.floor, &MeshOptions::meters());
            export_glb_with_options(
                &meters_mesh,
                GlbOptions {
                    biome,
                    resolution: tex_resolution,
                    embed_textures: true,
                    embed_lights: true,
                },
            )
            .map_err(|e| e.to_string())
        }
        ExportKind::Obj => {
            let meters_mesh = build_floor_mesh(&map.floor, &MeshOptions::meters());
            Ok(export_obj(&meters_mesh).into_bytes())
        }
        ExportKind::Tiled => floor_tiled_tmj(&map.floor, &TileOptions::default())
            .map(String::into_bytes)
            .map_err(|e| e.to_string()),
        ExportKind::Ldtk => floor_ldtk(&map.floor, &TileOptions::default())
            .map(String::into_bytes)
            .map_err(|e| e.to_string()),
        ExportKind::Dd2vtt => {
            let inv_s = 1.0 / f64::from(map.mesh.scale.max(1e-4));
            let torches: Vec<[f64; 2]> = map
                .mesh
                .torches
                .iter()
                .map(|t| {
                    [
                        f64::from(t.position[0]) * inv_s,
                        f64::from(t.position[2]) * inv_s,
                    ]
                })
                .collect();
            floor_dd2vtt(
                &map.floor,
                &style,
                &PngOptions {
                    width: 1600,
                    supersample: 2,
                },
                &map.mesh.contours,
                &torches,
            )
            .map(String::into_bytes)
            .map_err(|e| e.to_string())
        }
        ExportKind::Grid => floor_collision_grid(&map.floor, &TileOptions::default())
            .and_then(|g| serde_json::to_string_pretty(&g).map_err(Into::into))
            .map(String::into_bytes)
            .map_err(|e| e.to_string()),
        ExportKind::CampaignZip => export_campaign_zip(map, &style, biome, tex_resolution),
    }
}

fn export_campaign_zip(
    map: &GeneratedPayload,
    style: &Style,
    biome: MaterialBiome,
    tex_resolution: TextureResolution,
) -> Result<Vec<u8>, String> {
    let mut owned: Vec<(String, Vec<u8>)> = Vec::new();
    let floors: Vec<&Floor> = map
        .campaign
        .as_ref()
        .map_or_else(|| vec![map.floor.as_ref()], |c| c.floors.iter().collect());
    if let Some(camp) = &map.campaign {
        let camp_json = serde_json::to_string_pretty(camp).map_err(|e| e.to_string())?;
        owned.push(("campaign.json".into(), camp_json.into_bytes()));
    }
    for (idx, floor) in floors.iter().enumerate() {
        let num = idx + 1;
        let svg = floor_svg(floor, style).into_bytes();
        owned.push((format!("floor-{num:02}.svg"), svg));
        let metrics = tapiti_core::metrics::metrics_of(floor);
        let json_bytes = floor_export_json(floor, &metrics, &[])
            .map_err(|e| e.to_string())?
            .into_bytes();
        owned.push((format!("floor-{num:02}.json"), json_bytes));
        let mesh = build_floor_mesh(floor, &MeshOptions::meters());
        let glb = export_glb_with_options(
            &mesh,
            GlbOptions {
                biome,
                resolution: tex_resolution,
                embed_textures: true,
                embed_lights: true,
            },
        )
        .map_err(|e| e.to_string())?;
        owned.push((format!("floor-{num:02}.glb"), glb));
    }
    let refs: Vec<(&str, &[u8])> = owned
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    build_zip_store(&refs)
}

/// Asynchronous events delivered from the host (background thread or Web Worker) to the UI.
#[derive(Debug)]
pub enum HostEvent {
    Progress {
        work_id: u64,
        events: Vec<GenerationEvent>,
    },
    Generated {
        work_id: u64,
        result: Result<Box<GeneratedPayload>, String>,
    },
    Cancelled {
        work_id: u64,
    },
    ExplorerBatch {
        batch_id: u64,
        cards: Vec<ExplorerCard>,
    },
    Benchmark {
        work_id: u64,
        summary: String,
    },
    FileOpened {
        name: String,
        text: String,
    },
    Status(String),
}

/// Host-specific capabilities implemented by `apps/desktop` and `apps/lab-web`.
pub trait WorkbenchHost: Send + Sync + 'static {
    /// True when running inside `/lab` in a web browser.
    fn is_web(&self) -> bool;
    /// Available worker threads (Rayon threads on desktop, 1 or worker pool on web).
    fn worker_threads(&self) -> usize;
    /// Starts an asynchronous generation for `(size, seed, params)`.
    fn start_generate(&self, work_id: u64, size: Size, seed: u32, params: Params);
    /// Requests cancellation of the currently running generation.
    fn cancel_generate(&self);
    /// Starts an asynchronous Seed Explorer batch of `count` seeds beginning at `from_seed`.
    fn start_explorer(&self, batch_id: u64, params: Params, from_seed: u32, count: u32);
    /// Starts a 40-floor or 800-floor benchmark.
    fn start_benchmark(&self, work_id: u64, size: Size, kind: BenchmarkKind);
    /// Opens a JSON parameter file (native file dialog or browser file picker).
    fn request_open_json(&self);
    /// Saves arbitrary bytes to disk or triggers a browser download.
    fn request_save_file(&self, suggested_name: &str, mime: &str, ext: &str, bytes: Vec<u8>);
    /// Loads persisted favorites (disk JSON or `localStorage`).
    fn load_favorites(&self) -> Vec<FavoriteEntry>;
    /// Persists favorites (disk JSON or `localStorage`).
    fn save_favorites(&self, favorites: &[FavoriteEntry]);
    /// Reads initial state from URL query parameters on web (`None` on desktop).
    fn read_initial_permalink(&self) -> Option<PermalinkState>;
    /// Updates the browser URL query string (`no-op` on desktop).
    fn sync_permalink(&self, state: &PermalinkState);
    /// Base URL for shareable `/lab` permalinks.
    fn lab_base_url(&self) -> String;
    /// Navigates back to docs (web) or opens a URL.
    fn navigate(&self, url: &str);
    /// Drains all pending host events without blocking.
    fn poll_events(&self) -> Vec<HostEvent>;
}
