//! Deterministic 3D dungeon mesh builder (SDF -> Marching Squares -> walls, floors, pillars,
//! torches, walk spline) and pure-Rust `glTF` 2.0 (`.glb`) / Wavefront `.obj` exporters.
#![expect(
    clippy::suboptimal_flops,
    clippy::imprecise_flops,
    reason = "cross-platform and WASM determinism requires plain +, -, *, /, sqrt arithmetic"
)]

mod glb;
mod marching;
mod mesh;
mod obj;
mod sdf;
pub mod textures;

pub use glb::{GlbOptions, export_glb, export_glb_with_options};
pub use mesh::{
    DEFAULT_WALL_HEIGHT, FloorMesh, MeshOptions, SubMesh, TorchLight, Vertex, build_floor_mesh,
};
pub use obj::export_obj;
pub use sdf::SignedField;
pub use textures::{
    BiomeTextures, MaterialBiome, MipKind, TextureResolution, TextureSet, encode_png_rgba,
    generate_biome_textures, generate_mip_chain,
};
use thiserror::Error;

/// Error returned when encoding a 3D mesh to an export format fails.
#[derive(Debug, Error)]
pub enum MeshError {
    #[error("failed to serialize glTF JSON chunk: {0}")]
    Json(#[from] serde_json::Error),
    #[error("failed to encode PNG texture: {0}")]
    Png(#[from] png::EncodingError),
    #[error("mesh buffer exceeds 4 GiB glTF limit")]
    BufferTooLarge,
}
