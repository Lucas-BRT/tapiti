//! Rendering and multi-format exporters for Tapiti floors: SVG, PNG, versioned Floor JSON,
//! collision grids, Tiled `.tmj`, and `LDtk` `.ldtk`.
#![expect(
    clippy::suboptimal_flops,
    clippy::imprecise_flops,
    reason = "cross-platform and WASM determinism requires plain +, -, *, /, sqrt arithmetic"
)]

mod export_json;
mod grid;
mod ldtk;
mod png;
mod svg;
mod tiled;
mod vtt;

pub use export_json::{FLOOR_EXPORT_SCHEMA_VERSION, FloorExportV1, floor_export_json};
pub use grid::{CellKind, CollisionGrid, TileOptions, floor_collision_grid};
pub use ldtk::floor_ldtk;
pub use png::{PngOptions, floor_png};
pub use svg::{CLASS_NAMES, Style, Theme, floor_svg, view_box};
use thiserror::Error;
pub use tiled::floor_tiled_tmj;
pub use vtt::floor_dd2vtt;

/// Error returned when rendering or encoding a Tapiti floor export fails.
#[derive(Debug, Error)]
pub enum RenderError {
    #[error("failed to serialize JSON export: {0}")]
    Json(#[from] serde_json::Error),
    #[error("failed to encode PNG image: {0}")]
    Png(String),
    #[error("invalid export dimensions: {0}")]
    InvalidDimensions(&'static str),
}
