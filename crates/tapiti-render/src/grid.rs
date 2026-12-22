//! Deterministic 2D tile/collision grid rasterizer shared by Tiled, `LDtk`, and raw grid exports.

use crate::RenderError;
use serde::Serialize;
use tapiti_core::generate::{Floor, Role};
use tapiti_core::geom::Shape;

/// Tile sampling options shared by collision grid, Tiled, and `LDtk` exporters.
#[derive(Clone, Copy, Debug)]
pub struct TileOptions {
    /// Size of one tile in world units (pixels in Tapiti's floor space).
    pub tile_size: f64,
    /// Padding in tiles added around the floor bounding box.
    pub pad_tiles: usize,
}

impl Default for TileOptions {
    fn default() -> Self {
        Self {
            tile_size: 16.0,
            pad_tiles: 2,
        }
    }
}

/// Classification of one grid cell in a [`CollisionGrid`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[repr(u8)]
pub enum CellKind {
    Void = 0,
    Wall = 1,
    Floor = 2,
    Corridor = 3,
    Door = 4,
    Entrance = 5,
    Exit = 6,
}

impl CellKind {
    #[must_use]
    pub const fn is_walkable(self) -> bool {
        matches!(
            self,
            Self::Floor | Self::Corridor | Self::Door | Self::Entrance | Self::Exit
        )
    }

    #[must_use]
    pub const fn tile_id(self) -> u32 {
        self as u32
    }
}

/// 2D tile grid rasterization of a Tapiti [`Floor`].
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollisionGrid {
    pub width: usize,
    pub height: usize,
    pub tile_size: f64,
    pub origin: [f64; 2],
    pub cells: Vec<u8>,
}

fn point_in_shape(shape: &Shape, x: f64, y: f64) -> bool {
    match shape {
        Shape::Disc { c, r } => {
            let dx = x - c[0];
            let dy = y - c[1];
            dx * dx + dy * dy <= r * r
        }
        Shape::Poly { pts } => {
            let n = pts.len();
            if n < 3 {
                return false;
            }
            let mut inside = false;
            let mut j = n - 1;
            for i in 0..n {
                let [xi, yi] = pts[i];
                let [xj, yj] = pts[j];
                if (yi > y) != (yj > y) && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi {
                    inside = !inside;
                }
                j = i;
            }
            inside
        }
    }
}

fn point_on_segment(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64, half_w: f64) -> bool {
    let dx = bx - ax;
    let dy = by - ay;
    let l2 = dx * dx + dy * dy;
    let t = if l2 > 0.0 {
        (((px - ax) * dx + (py - ay) * dy) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let qx = ax + t * dx - px;
    let qy = ay + t * dy - py;
    qx * qx + qy * qy <= half_w * half_w
}

/// Rasterizes `floor` onto an orthogonal collision grid.
///
/// # Errors
///
/// Returns [`RenderError::InvalidDimensions`] if `tile_size` is non-positive or produces an oversized grid.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "tile counts are explicitly validated against maximum grid bounds"
)]
pub fn floor_collision_grid(
    floor: &Floor,
    opts: &TileOptions,
) -> Result<CollisionGrid, RenderError> {
    if !opts.tile_size.is_finite() || opts.tile_size < 2.0 {
        return Err(RenderError::InvalidDimensions(
            "tile_size must be finite and at least 2.0",
        ));
    }
    let x0 = floor.grid_x.first().copied().unwrap_or(0.0);
    let y0 = floor.grid_y.first().copied().unwrap_or(0.0);
    let x1 = floor.grid_x.last().copied().unwrap_or(x0 + 100.0);
    let y1 = floor.grid_y.last().copied().unwrap_or(y0 + 100.0);
    let pad = (opts.pad_tiles as f64) * opts.tile_size;
    let ox = x0 - pad;
    let oy = y0 - pad;
    let width = (((x1 - x0) / opts.tile_size).ceil() as usize) + 2 * opts.pad_tiles;
    let height = (((y1 - y0) / opts.tile_size).ceil() as usize) + 2 * opts.pad_tiles;
    if width == 0 || height == 0 || width.saturating_mul(height) > 2_000_000 {
        return Err(RenderError::InvalidDimensions(
            "resulting collision grid exceeds 2,000,000 tiles",
        ));
    }

    let mut kinds = vec![CellKind::Void; width * height];
    let half_corr = (floor.params.width * 0.5).max(opts.tile_size * 0.45);

    for gy in 0..height {
        let wy = oy + (gy as f64 + 0.5) * opts.tile_size;
        for gx in 0..width {
            let wx = ox + (gx as f64 + 0.5) * opts.tile_size;
            let mut kind = CellKind::Void;
            for r in floor.rooms.iter().filter(|rm| rm.alive) {
                if wx < r.bounds.lo[0]
                    || wx > r.bounds.hi[0]
                    || wy < r.bounds.lo[1]
                    || wy > r.bounds.hi[1]
                {
                    continue;
                }
                if point_in_shape(&r.shape, wx, wy) {
                    kind = match r.role {
                        Role::Entrance => CellKind::Entrance,
                        Role::Exit => CellKind::Exit,
                        Role::Plain => CellKind::Floor,
                    };
                    break;
                }
            }
            if kind == CellKind::Void {
                'edges: for e in &floor.edges {
                    for seg in e.pts.windows(2) {
                        if point_on_segment(
                            wx, wy, seg[0][0], seg[0][1], seg[1][0], seg[1][1], half_corr,
                        ) {
                            kind = CellKind::Corridor;
                            break 'edges;
                        }
                    }
                }
            }
            kinds[gy * width + gx] = kind;
        }
    }

    mark_doors(floor, &mut kinds, width, height, ox, oy, opts.tile_size);
    promote_walls(&mut kinds, width, height);

    let cells = kinds.into_iter().map(|k| k as u8).collect();
    Ok(CollisionGrid {
        width,
        height,
        tile_size: opts.tile_size,
        origin: [ox, oy],
        cells,
    })
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "door tile coordinates are checked against grid bounds"
)]
fn mark_doors(
    floor: &Floor,
    kinds: &mut [CellKind],
    width: usize,
    height: usize,
    ox: f64,
    oy: f64,
    tile_size: f64,
) {
    let door_r = (tile_size * 0.75).max(floor.params.width * 0.35);
    for r in floor.rooms.iter().filter(|rm| rm.alive) {
        for port in &r.used {
            let gx = ((port.p[0] - ox) / tile_size).floor() as isize;
            let gy = ((port.p[1] - oy) / tile_size).floor() as isize;
            for dy in -1..=1isize {
                for dx in -1..=1isize {
                    let nx = gx + dx;
                    let ny = gy + dy;
                    if nx >= 0 && ny >= 0 && (nx as usize) < width && (ny as usize) < height {
                        let wx = ox + (nx as f64 + 0.5) * tile_size;
                        let wy = oy + (ny as f64 + 0.5) * tile_size;
                        let dist2 = (wx - port.p[0]).powi(2) + (wy - port.p[1]).powi(2);
                        let idx = (ny as usize) * width + (nx as usize);
                        if dist2 <= door_r * door_r && kinds[idx] == CellKind::Corridor {
                            kinds[idx] = CellKind::Door;
                        }
                    }
                }
            }
        }
    }
}

#[expect(
    clippy::cast_sign_loss,
    reason = "neighbor indices are checked non-negative before casting"
)]
fn promote_walls(kinds: &mut [CellKind], width: usize, height: usize) {
    let snapshot = kinds.to_vec();
    for gy in 0..height {
        for gx in 0..width {
            let idx = gy * width + gx;
            if snapshot[idx] != CellKind::Void {
                continue;
            }
            let mut touches_walkable = false;
            for dy in -1..=1isize {
                for dx in -1..=1isize {
                    if dx == 0 && dy == 0 {
                        continue;
                    }
                    let nx = gx.cast_signed() + dx;
                    let ny = gy.cast_signed() + dy;
                    if nx >= 0
                        && ny >= 0
                        && (nx as usize) < width
                        && (ny as usize) < height
                        && snapshot[(ny as usize) * width + (nx as usize)].is_walkable()
                    {
                        touches_walkable = true;
                    }
                }
            }
            if touches_walkable {
                kinds[idx] = CellKind::Wall;
            }
        }
    }
}
