//! Signed distance field over rooms and corridors (Rust port of `apps/site/assets/walk/build.js`).

use std::collections::HashMap;
use tapiti_core::generate::Floor;
use tapiti_core::geom::Shape;

pub(crate) const CELL: f64 = 4.0;
const BUCKET: f64 = 64.0;
const FAR: f64 = -16.0;

#[derive(Clone)]
enum FieldItem {
    Disc {
        cx: f64,
        cy: f64,
        r: f64,
        box_: [f64; 4],
    },
    Poly {
        pts: Vec<[f64; 2]>,
        box_: [f64; 4],
    },
    Seg {
        ax: f64,
        ay: f64,
        bx: f64,
        by: f64,
        half: f64,
        box_: [f64; 4],
    },
}

impl FieldItem {
    const fn bounds(&self) -> [f64; 4] {
        match *self {
            Self::Disc { box_, .. } | Self::Poly { box_, .. } | Self::Seg { box_, .. } => box_,
        }
    }

    fn value(&self, x: f64, y: f64) -> f64 {
        match self {
            Self::Disc { cx, cy, r, .. } => {
                let dx = x - cx;
                let dy = y - cy;
                r - (dx * dx + dy * dy).sqrt()
            }
            Self::Poly { pts, .. } => polygon_value(pts, x, y),
            Self::Seg {
                ax,
                ay,
                bx,
                by,
                half,
                ..
            } => half - point_segment(x, y, *ax, *ay, *bx, *by),
        }
    }
}

#[derive(Clone, Debug)]
pub struct SignedField {
    pub(crate) nx: usize,
    pub(crate) ny: usize,
    pub(crate) ox: f64,
    pub(crate) oy: f64,
    pub(crate) cell: f64,
    pub(crate) values: Vec<f32>,
    pub(crate) bounds: [f64; 4],
}

impl SignedField {
    /// Bilinear interpolation of the signed distance field at world point `(x, y)`.
    /// Positive inside rooms and corridors, `0.0` on walls, negative outside.
    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        clippy::many_single_char_names,
        reason = "bilinear grid coordinates (x, y, i, j) are clamped within field dimensions"
    )]
    pub fn value_at(&self, x: f64, y: f64) -> f64 {
        if self.nx < 2 || self.ny < 2 {
            return FAR;
        }
        let fx = (x - self.ox) / self.cell;
        let fy = (y - self.oy) / self.cell;
        let i = (fx.floor() as isize).clamp(0, (self.nx - 2).cast_signed()) as usize;
        let j = (fy.floor() as isize).clamp(0, (self.ny - 2).cast_signed()) as usize;
        let tx = fx - i as f64;
        let ty = fy - j as f64;
        let v = &self.values;
        let top =
            f64::from(v[j * self.nx + i]) * (1.0 - tx) + f64::from(v[j * self.nx + i + 1]) * tx;
        let bottom = f64::from(v[(j + 1) * self.nx + i]) * (1.0 - tx)
            + f64::from(v[(j + 1) * self.nx + i + 1]) * tx;
        top * (1.0 - ty) + bottom * ty
    }

    /// Unit inward gradient pointing away from the nearest wall toward walkable floor space.
    #[must_use]
    pub fn gradient_at(&self, x: f64, y: f64) -> [f64; 2] {
        let eps = self.cell * 0.5;
        let gx = self.value_at(x + eps, y) - self.value_at(x - eps, y);
        let gy = self.value_at(x, y + eps) - self.value_at(x, y - eps);
        let len = (gx * gx + gy * gy).sqrt();
        if len <= 1e-6 {
            [0.0, 0.0]
        } else {
            [gx / len, gy / len]
        }
    }

    /// Resolves a horizontal walk move `from -> to` (in scaled 3D XZ coordinates) with smooth
    /// SDF wall sliding so the camera stays at least `radius` units inside walkable rooms/corridors.
    #[must_use]
    #[expect(
        clippy::cast_possible_truncation,
        reason = "resolved walk position maps directly back to f32 camera coordinates"
    )]
    pub fn resolve_walk_step(
        &self,
        from: [f32; 2],
        to: [f32; 2],
        radius: f32,
        scale: f32,
    ) -> [f32; 2] {
        let inv_s = 1.0 / f64::from(scale.max(1e-4));
        let from_w = [f64::from(from[0]) * inv_s, f64::from(from[1]) * inv_s];
        let mut cur = [f64::from(to[0]) * inv_s, f64::from(to[1]) * inv_s];
        let r_w = f64::from(radius.max(0.5)) * inv_s;

        // Allow escaping if the camera started outside walkable bounds (e.g. teleported out).
        let from_d = self.value_at(from_w[0], from_w[1]);
        if from_d < 0.0 && self.value_at(cur[0], cur[1]) > from_d {
            return to;
        }

        for _ in 0..4 {
            let d = self.value_at(cur[0], cur[1]);
            if d >= r_w {
                break;
            }
            let g = self.gradient_at(cur[0], cur[1]);
            if g[0] == 0.0 && g[1] == 0.0 {
                break;
            }
            let push = (r_w - d) + 0.15;
            cur[0] += g[0] * push;
            cur[1] += g[1] * push;
        }

        // Prevent tunneling through thin walls when starting solidly inside.
        if from_d >= r_w * 0.5 && self.value_at(cur[0], cur[1]) < r_w * 0.4 {
            return from;
        }
        let s = f64::from(scale);
        [(cur[0] * s) as f32, (cur[1] * s) as f32]
    }
}

pub(crate) fn point_segment(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let dx = bx - ax;
    let dy = by - ay;
    let len2 = dx * dx + dy * dy;
    let mut t = if len2 > 0.0 {
        ((px - ax) * dx + (py - ay) * dy) / len2
    } else {
        0.0
    };
    t = t.clamp(0.0, 1.0);
    let qx = ax + t * dx - px;
    let qy = ay + t * dy - py;
    (qx * qx + qy * qy).sqrt()
}

fn polygon_value(pts: &[[f64; 2]], px: f64, py: f64) -> f64 {
    let count = pts.len();
    if count < 3 {
        return FAR;
    }
    let mut inside = false;
    let mut nearest = f64::INFINITY;
    let mut prev = count - 1;
    for curr in 0..count {
        let [xi, yi] = pts[curr];
        let [xj, yj] = pts[prev];
        if (yi > py) != (yj > py) && px < ((xj - xi) * (py - yi)) / (yj - yi) + xi {
            inside = !inside;
        }
        let dist = point_segment(px, py, xj, yj, xi, yi);
        if dist < nearest {
            nearest = dist;
        }
        prev = curr;
    }
    if inside { nearest } else { -nearest }
}

fn collect_items(floor: &Floor) -> Vec<FieldItem> {
    let half = floor.params.width / 2.0;
    let mut items = Vec::new();
    for room in floor.rooms.iter().filter(|r| r.alive) {
        match &room.shape {
            Shape::Disc { c, r } => items.push(FieldItem::Disc {
                cx: c[0],
                cy: c[1],
                r: *r,
                box_: [c[0] - r, c[1] - r, c[0] + r, c[1] + r],
            }),
            Shape::Poly { pts } => {
                let mut b = [
                    f64::INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::NEG_INFINITY,
                ];
                for &[x, y] in pts {
                    b[0] = b[0].min(x);
                    b[1] = b[1].min(y);
                    b[2] = b[2].max(x);
                    b[3] = b[3].max(y);
                }
                items.push(FieldItem::Poly {
                    pts: pts.clone(),
                    box_: b,
                });
            }
        }
    }
    for edge in &floor.edges {
        for seg in edge.pts.windows(2) {
            let [ax, ay] = seg[0];
            let [bx, by] = seg[1];
            items.push(FieldItem::Seg {
                ax,
                ay,
                bx,
                by,
                half,
                box_: [
                    ax.min(bx) - half,
                    ay.min(by) - half,
                    ax.max(bx) + half,
                    ay.max(by) + half,
                ],
            });
        }
    }
    items
}

fn world_bounds(floor: &Floor, items: &[FieldItem]) -> [f64; 4] {
    let mut x0 = floor.grid_x.first().copied().unwrap_or(0.0);
    let mut y0 = floor.grid_y.first().copied().unwrap_or(0.0);
    let mut x1 = floor.grid_x.last().copied().unwrap_or(x0 + 100.0);
    let mut y1 = floor.grid_y.last().copied().unwrap_or(y0 + 100.0);
    for item in items {
        let b = item.bounds();
        x0 = x0.min(b[0]);
        y0 = y0.min(b[1]);
        x1 = x1.max(b[2]);
        y1 = y1.max(b[3]);
    }
    [x0, y0, x1, y1]
}

/// Upper target for SDF grid samples before `adaptive_cell_size` coarsens the cell pitch.
/// Standard `small`, `medium`, `large`, and `huge` floors remain strictly under this cap at `4.0`.
const MAX_SDF_CELLS: f64 = 600_000.0;

#[must_use]
pub(crate) fn adaptive_cell_size(bounds: [f64; 4], requested: f64) -> f64 {
    let base = requested.max(2.0);
    let w = (bounds[2] - bounds[0]).max(1.0);
    let h = (bounds[3] - bounds[1]).max(1.0);
    let cells = (w / base) * (h / base);
    if cells <= MAX_SDF_CELLS {
        base
    } else {
        let scaled = ((w * h) / MAX_SDF_CELLS).sqrt().ceil();
        scaled.max(base)
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "SDF grid dimensions and bucket keys are bounded by world extent"
)]
pub(crate) fn sample_field(floor: &Floor, cell_size: f64) -> SignedField {
    let items = collect_items(floor);
    let bounds = world_bounds(floor, &items);
    let cell = adaptive_cell_size(bounds, cell_size);
    let [x0, y0, x1, y1] = bounds;
    let ox = x0 - 2.0 * cell;
    let oy = y0 - 2.0 * cell;
    let nx = (((x1 - x0) / cell).floor().max(1.0) as usize) + 5;
    let ny = (((y1 - y0) / cell).floor().max(1.0) as usize) + 5;

    let margin = 3.0 * cell;
    let mut buckets: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for (idx, item) in items.iter().enumerate() {
        let b = item.bounds();
        let bx0 = ((b[0] - margin) / BUCKET).floor() as i32;
        let by0 = ((b[1] - margin) / BUCKET).floor() as i32;
        let bx1 = ((b[2] + margin) / BUCKET).floor() as i32;
        let by1 = ((b[3] + margin) / BUCKET).floor() as i32;
        for by in by0..=by1 {
            for bx in bx0..=bx1 {
                buckets.entry((bx, by)).or_default().push(idx);
            }
        }
    }

    let mut values = vec![FAR as f32; nx * ny];
    let fill_rows = |start_row: usize, slice: &mut [f32]| {
        for (local_j, row) in slice.chunks_mut(nx).enumerate() {
            let row_idx = start_row + local_j;
            let wy = oy + (row_idx as f64) * cell;
            let by = (wy / BUCKET).floor() as i32;
            for (col_idx, dst) in row.iter_mut().enumerate() {
                let wx = ox + (col_idx as f64) * cell;
                let bx = (wx / BUCKET).floor() as i32;
                let mut best = FAR;
                if let Some(list) = buckets.get(&(bx, by)) {
                    for &idx in list {
                        let candidate = items[idx].value(wx, wy);
                        if candidate > best {
                            best = candidate;
                        }
                    }
                }
                let clamped = if best > -FAR { -FAR } else { best };
                *dst = clamped as f32;
            }
        }
    };

    #[cfg(not(target_family = "wasm"))]
    if nx * ny >= 16_384 && ny >= 4 {
        let threads = std::thread::available_parallelism()
            .map_or(1, std::num::NonZeroUsize::get)
            .clamp(1, 16)
            .min(ny);
        let rows_per_chunk = ny.div_ceil(threads);
        std::thread::scope(|scope| {
            for (chunk_idx, chunk) in values.chunks_mut(rows_per_chunk * nx).enumerate() {
                let start_row = chunk_idx * rows_per_chunk;
                scope.spawn(move || fill_rows(start_row, chunk));
            }
        });
    } else {
        fill_rows(0, &mut values);
    }
    #[cfg(target_family = "wasm")]
    fill_rows(0, &mut values);

    SignedField {
        nx,
        ny,
        ox,
        oy,
        cell,
        values,
        bounds,
    }
}
