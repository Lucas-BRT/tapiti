//! 3D dungeon mesh assembly: floor tiles/polygons, continuous Marching Squares walls,
//! junction pillars, wall torch sconces & flame quads, SDF ambient occlusion, and camera walk waypoints.

use crate::marching::extract_contours;
use crate::sdf::{CELL, SignedField, sample_field};
use serde::Serialize;
use std::f64::consts::PI;
use tapiti_core::generate::{Floor, Node, Role};
use tapiti_core::geom::{Shape, V};
use tapiti_core::params::ShapeClass;

/// Default vertical height of walls in floor world units.
pub const DEFAULT_WALL_HEIGHT: f32 = 60.0;

/// Uniform world-unit tile pitch shared by floors, corridors, walls, and pillars.
const TILE_UNITS: f32 = 64.0;
const UV_SCALE: f32 = 1.0 / TILE_UNITS;

/// Options controlling 3D mesh generation.
#[derive(Clone, Copy, Debug)]
pub struct MeshOptions {
    pub wall_height: f32,
    /// SDF sampling grid spacing in floor world units (defaults to `4.0`).
    pub sdf_cell: f64,
    /// Uniform scale applied to all exported 3D coordinates (e.g. `0.02` converts 50px -> 1m).
    pub scale: f32,
    /// Number of segments used when tessellating circular disc rooms.
    pub disc_segments: usize,
}

impl Default for MeshOptions {
    fn default() -> Self {
        Self {
            wall_height: DEFAULT_WALL_HEIGHT,
            sdf_cell: CELL,
            scale: 1.0,
            disc_segments: 32,
        }
    }
}

impl MeshOptions {
    /// Physical meter-scale export preset (`scale = 0.05` -> 3.0 m walls, ~2.5 m corridors)
    /// suitable for Blender, Godot, and Unity.
    #[must_use]
    pub fn meters() -> Self {
        Self {
            scale: 0.05,
            ..Self::default()
        }
    }
}

/// One interleaved vertex shared by `wgpu` rendering and `.glb`/`.obj` export.
///
/// `color.a` carries baked ambient occlusion (or torch phase on flame vertices).
/// `tangent` follows glTF 2.0 convention (`xyz` unit tangent along `+U`, `w` handedness so
/// `B = cross(N, T) * w` aligns with normal-map `+Y`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub tangent: [f32; 4],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

/// A named triangle sub-mesh (floor, walls, pillars, sconces, flames).
#[derive(Clone, Debug, Default, Serialize)]
pub struct SubMesh {
    pub name: String,
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl SubMesh {
    /// Packs vertex records into tight little-endian bytes
    /// (`position[3], normal[3], tangent[4], uv[2], color[4]`, 64 bytes/vertex)
    /// without using `unsafe` or `bytemuck::Pod`.
    #[must_use]
    pub fn pack_vertices_le(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.vertices.len() * 64);
        for v in &self.vertices {
            for c in v.position {
                out.extend_from_slice(&c.to_le_bytes());
            }
            for c in v.normal {
                out.extend_from_slice(&c.to_le_bytes());
            }
            for c in v.tangent {
                out.extend_from_slice(&c.to_le_bytes());
            }
            for c in v.uv {
                out.extend_from_slice(&c.to_le_bytes());
            }
            for c in v.color {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        out
    }

    /// Packs `u32` triangle indices into tight little-endian bytes.
    #[must_use]
    pub fn pack_indices_le(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.indices.len() * 4);
        for &idx in &self.indices {
            out.extend_from_slice(&idx.to_le_bytes());
        }
        out
    }

    fn push_quad(
        &mut self,
        pts: [[f32; 3]; 4],
        normal: [f32; 3],
        tangent: [f32; 4],
        uvs: [[f32; 2]; 4],
        colors: [[f32; 4]; 4],
    ) {
        let Ok(base) = u32::try_from(self.vertices.len()) else {
            return;
        };
        for i in 0..4 {
            self.vertices.push(Vertex {
                position: pts[i],
                normal,
                tangent,
                uv: uvs[i],
                color: colors[i],
            });
        }
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
}

/// A deterministic wall-mounted torch light anchor.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct TorchLight {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub phase: f32,
}

/// Complete deterministic 3D representation of a Tapiti [`Floor`].
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FloorMesh {
    pub scale: f32,
    pub bounds_min: [f32; 3],
    pub bounds_max: [f32; 3],
    pub floor: SubMesh,
    pub ceiling: SubMesh,
    pub walls: SubMesh,
    pub pillars: SubMesh,
    pub sconces: SubMesh,
    pub flames: SubMesh,
    pub torches: Vec<TorchLight>,
    pub walk_path: Vec<[f32; 3]>,
    pub contours: Vec<Vec<[f64; 2]>>,
    #[serde(skip)]
    pub sdf: Option<SignedField>,
}

const fn room_color(cls: ShapeClass, role: Role, leaf: bool) -> [f32; 4] {
    match role {
        Role::Entrance => [0.29, 0.76, 0.42, 1.0],
        Role::Exit => [0.94, 0.54, 0.24, 1.0],
        Role::Plain => {
            let base = match cls {
                ShapeClass::Rect => [0.29, 0.42, 0.60, 1.0],
                ShapeClass::Disc => [0.16, 0.66, 0.60, 1.0],
                ShapeClass::Oct => [0.61, 0.47, 0.82, 1.0],
                ShapeClass::L => [0.81, 0.52, 0.24, 1.0],
                ShapeClass::Star => [0.82, 0.68, 0.22, 1.0],
            };
            if leaf {
                [base[0] * 0.85, base[1] * 0.85, base[2] * 0.85, 1.0]
            } else {
                base
            }
        }
    }
}

const CORRIDOR_COLOR: [f32; 4] = [0.35, 0.31, 0.27, 1.0];
const WALL_COLOR: [f32; 4] = [0.64, 0.58, 0.51, 1.0];
const PILLAR_COLOR: [f32; 4] = [0.76, 0.71, 0.63, 1.0];
const SCONCE_COLOR: [f32; 4] = [0.46, 0.42, 0.38, 1.0];
const FLOOR_TANGENT: [f32; 4] = [1.0, 0.0, 0.0, 1.0];

/// Builds a deterministic 3D mesh from a [`Floor`].
#[must_use]
#[expect(
    clippy::cast_possible_truncation,
    reason = "world geometry coordinates map directly to f32 GPU/glTF coordinates"
)]
pub fn build_floor_mesh(floor: &Floor, opts: &MeshOptions) -> FloorMesh {
    let s = opts.scale;
    let wall_h = opts.wall_height * s;
    let field = sample_field(floor, opts.sdf_cell);
    let contours = extract_contours(&field, field.cell);

    let mut floor_sub = SubMesh {
        name: "Floor".into(),
        ..SubMesh::default()
    };
    let mut walls_sub = SubMesh {
        name: "Walls".into(),
        ..SubMesh::default()
    };
    let mut pillars_sub = SubMesh {
        name: "Pillars".into(),
        ..SubMesh::default()
    };
    let mut sconces_sub = SubMesh {
        name: "Sconces".into(),
        ..SubMesh::default()
    };
    let mut flames_sub = SubMesh {
        name: "Flames".into(),
        ..SubMesh::default()
    };

    build_floor_geometry(floor, opts, &field, &mut floor_sub);
    let ceiling_sub = build_ceiling_from_floor(&floor_sub, wall_h);
    let torches = build_wall_geometry(&contours, opts.wall_height, s, &mut walls_sub);
    build_pillar_geometry(floor, opts.wall_height, s, &mut pillars_sub);
    build_torch_geometry(&torches, s, &mut sconces_sub, &mut flames_sub);
    let walk_path = build_walk_path(floor, wall_h, s);

    let [x0, y0, x1, y1] = field.bounds;
    FloorMesh {
        scale: s,
        bounds_min: [(x0 as f32) * s, 0.0, (y0 as f32) * s],
        bounds_max: [(x1 as f32) * s, wall_h, (y1 as f32) * s],
        floor: floor_sub,
        ceiling: ceiling_sub,
        walls: walls_sub,
        pillars: pillars_sub,
        sconces: sconces_sub,
        flames: flames_sub,
        torches,
        walk_path,
        contours,
        sdf: Some(field),
    }
}

/// Mirrors floor triangles into a downward-facing stone ceiling at `y = wall_h`.
/// Front faces point `-Y` so backface culling keeps Orbit view open from above while
/// closing the dungeon roof cleanly in first-person Walk mode.
fn build_ceiling_from_floor(floor_sub: &SubMesh, wall_h: f32) -> SubMesh {
    let vertices = floor_sub
        .vertices
        .iter()
        .map(|v| {
            let ao = 0.55 + 0.45 * ((v.color[3] - 0.5) * 2.0).clamp(0.0, 1.0);
            Vertex {
                position: [v.position[0], wall_h, v.position[2]],
                normal: [0.0, -1.0, 0.0],
                tangent: [1.0, 0.0, 0.0, -1.0],
                uv: v.uv,
                color: [WALL_COLOR[0], WALL_COLOR[1], WALL_COLOR[2], ao],
            }
        })
        .collect();
    let mut indices = Vec::with_capacity(floor_sub.indices.len());
    for tri in floor_sub.indices.as_chunks::<3>().0 {
        indices.extend_from_slice(&[tri[0], tri[2], tri[1]]);
    }
    SubMesh {
        name: "Ceiling".into(),
        vertices,
        indices,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "SDF AO normalized in [0.5, 1.0] maps directly to f32"
)]
fn floor_ao(field: &SignedField, x: f64, y: f64) -> f32 {
    let dist = (field.value_at(x, y) / 16.0).clamp(0.0, 1.0) as f32;
    0.50 + 0.50 * dist
}

const fn with_ao(color: [f32; 4], ao: f32) -> [f32; 4] {
    [color[0], color[1], color[2], ao]
}

fn build_floor_geometry(floor: &Floor, opts: &MeshOptions, field: &SignedField, out: &mut SubMesh) {
    build_room_floors(floor, opts, field, out);
    build_corridor_floors(floor, opts.scale, field, out);
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "tessellation converts small loop indices and coordinates to f32"
)]
fn build_room_floors(floor: &Floor, opts: &MeshOptions, field: &SignedField, out: &mut SubMesh) {
    let s = opts.scale;
    for room in floor.rooms.iter().filter(|r| r.alive) {
        let base_color = room_color(room.cls, room.role, room.leaf);
        match &room.shape {
            Shape::Disc { c, r } => {
                let segs = opts.disc_segments.max(12);
                let Ok(center_idx) = u32::try_from(out.vertices.len()) else {
                    continue;
                };
                out.vertices.push(Vertex {
                    position: [(c[0] as f32) * s, 0.0, (c[1] as f32) * s],
                    normal: [0.0, 1.0, 0.0],
                    tangent: FLOOR_TANGENT,
                    uv: [(c[0] as f32) * UV_SCALE, (c[1] as f32) * UV_SCALE],
                    color: with_ao(base_color, floor_ao(field, c[0], c[1])),
                });
                for i in 0..segs {
                    let a = 2.0 * PI * (i as f64) / (segs as f64);
                    let px = c[0] + r * a.cos();
                    let py = c[1] + r * a.sin();
                    out.vertices.push(Vertex {
                        position: [(px as f32) * s, 0.0, (py as f32) * s],
                        normal: [0.0, 1.0, 0.0],
                        tangent: FLOOR_TANGENT,
                        uv: [(px as f32) * UV_SCALE, (py as f32) * UV_SCALE],
                        color: with_ao(base_color, floor_ao(field, px, py)),
                    });
                }
                for i in 0..segs {
                    let next = (i + 1) % segs;
                    if let (Ok(a), Ok(b)) = (u32::try_from(i + 1), u32::try_from(next + 1)) {
                        out.indices.extend_from_slice(&[
                            center_idx,
                            center_idx + b,
                            center_idx + a,
                        ]);
                    }
                }
            }
            Shape::Poly { pts } => {
                for [a, b, c] in triangulate_polygon(pts) {
                    let Ok(base) = u32::try_from(out.vertices.len()) else {
                        break;
                    };
                    for p in [a, c, b] {
                        out.vertices.push(Vertex {
                            position: [(p[0] as f32) * s, 0.0, (p[1] as f32) * s],
                            normal: [0.0, 1.0, 0.0],
                            tangent: FLOOR_TANGENT,
                            uv: [(p[0] as f32) * UV_SCALE, (p[1] as f32) * UV_SCALE],
                            color: with_ao(base_color, floor_ao(field, p[0], p[1])),
                        });
                    }
                    out.indices.extend_from_slice(&[base, base + 1, base + 2]);
                }
            }
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "corridor floor coordinates map directly to f32"
)]
fn build_corridor_floors(floor: &Floor, s: f32, field: &SignedField, out: &mut SubMesh) {
    let half = floor.params.width * 0.5;
    let y_corr = -0.05 * s;
    for edge in &floor.edges {
        for seg in edge.pts.windows(2) {
            let [ax, ay] = seg[0];
            let [bx, by] = seg[1];
            let dx = bx - ax;
            let dy = by - ay;
            let len = (dx * dx + dy * dy).sqrt();
            if len < 1e-6 {
                continue;
            }
            let nx = -dy / len * half;
            let ny = dx / len * half;
            let ex = dx / len * (half * 0.35);
            let ey = dy / len * (half * 0.35);
            let w0 = [ax - ex + nx, ay - ey + ny];
            let w1 = [ax - ex - nx, ay - ey - ny];
            let w2 = [bx + ex - nx, by + ey - ny];
            let w3 = [bx + ex + nx, by + ey + ny];
            let pts_world = [w0, w3, w2, w1];
            let pts = pts_world.map(|w| [(w[0] as f32) * s, y_corr, (w[1] as f32) * s]);
            let uvs = pts_world.map(|w| [(w[0] as f32) * UV_SCALE, (w[1] as f32) * UV_SCALE]);
            let colors = pts_world.map(|w| with_ao(CORRIDOR_COLOR, floor_ao(field, w[0], w[1])));
            out.push_quad(pts, [0.0, 1.0, 0.0], FLOOR_TANGENT, uvs, colors);
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "wall quad vertex coordinates and torch phase hashing fit cleanly in f32"
)]
fn build_wall_geometry(
    contours: &[Vec<[f64; 2]>],
    wall_height_world: f32,
    s: f32,
    out: &mut SubMesh,
) -> Vec<TorchLight> {
    let mut torches: Vec<TorchLight> = Vec::new();
    let mut dist_since_torch = 120.0f64;
    let torch_spacing = 240.0f64;
    let mut u_acc = 0.0f32;
    let wall_h = wall_height_world * s;
    let skirt_world = 16.0f32.min(wall_height_world * 0.4);
    let skirt_h = skirt_world * s;
    let v_bottom = wall_height_world * UV_SCALE;
    let v_skirt = (wall_height_world - skirt_world) * UV_SCALE;
    let v_top = 0.0f32;
    let base_col = with_ao(WALL_COLOR, 0.45);
    let lit_col = with_ao(WALL_COLOR, 1.0);

    for loop_pts in contours {
        let n = loop_pts.len();
        if n < 3 {
            continue;
        }
        for i in 0..n {
            let a = loop_pts[i];
            let b = loop_pts[(i + 1) % n];
            let dx = b[0] - a[0];
            let dy = b[1] - a[1];
            let len = (dx * dx + dy * dy).sqrt();
            if len < 1e-4 {
                continue;
            }
            // Floor lies on (-dy, dx) side of oriented loop, so inward wall normal is (-dy/len, 0, dx/len).
            let tx = (dx / len) as f32;
            let tz = (dy / len) as f32;
            let nx = -tz;
            let nz = tx;
            let normal = [nx, 0.0, nz];
            let tangent = [tx, 0.0, tz, 1.0];
            let ax = (a[0] as f32) * s;
            let az = (a[1] as f32) * s;
            let bx = (b[0] as f32) * s;
            let bz = (b[1] as f32) * s;
            let du = (len as f32) * UV_SCALE;
            let u0 = u_acc;
            let u1 = u_acc + du;

            // Lower contact-shadow skirt (`y = 0..skirt_h`) for smooth wall-base AO.
            out.push_quad(
                [
                    [ax, 0.0, az],
                    [bx, 0.0, bz],
                    [bx, skirt_h, bz],
                    [ax, skirt_h, az],
                ],
                normal,
                tangent,
                [[u0, v_bottom], [u1, v_bottom], [u1, v_skirt], [u0, v_skirt]],
                [base_col, base_col, lit_col, lit_col],
            );
            // Upper masonry courses (`y = skirt_h..wall_h`).
            out.push_quad(
                [
                    [ax, skirt_h, az],
                    [bx, skirt_h, bz],
                    [bx, wall_h, bz],
                    [ax, wall_h, az],
                ],
                normal,
                tangent,
                [[u0, v_skirt], [u1, v_skirt], [u1, v_top], [u0, v_top]],
                [lit_col, lit_col, lit_col, lit_col],
            );
            u_acc = u1;

            dist_since_torch += len;
            if dist_since_torch >= torch_spacing && len >= 24.0 && torches.len() < 48 {
                dist_since_torch = 0.0;
                #[expect(
                    clippy::manual_midpoint,
                    reason = "plain division preserves cross-platform float determinism"
                )]
                let mx = ((a[0] + b[0]) / 2.0) as f32 * s + nx * 6.0 * s;
                #[expect(
                    clippy::manual_midpoint,
                    reason = "plain division preserves cross-platform float determinism"
                )]
                let mz = ((a[1] + b[1]) / 2.0) as f32 * s + nz * 6.0 * s;
                let idx = torches.len() as u32;
                let phase = (idx.wrapping_mul(2_654_435_761) & 0xffff) as f32 / 65536.0;
                torches.push(TorchLight {
                    position: [mx, wall_h * 0.58, mz],
                    normal,
                    phase,
                });
            }
        }
    }
    torches
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "junction pillar coordinates map directly to f32"
)]
fn build_pillar_geometry(floor: &Floor, wall_height_world: f32, s: f32, out: &mut SubMesh) {
    let half_world = (floor.params.width * 0.14).max(4.0) as f32;
    let half = half_world * s;
    let offset = (floor.params.width * 0.52) as f32 * s;
    let h_world = wall_height_world * 1.02;
    for node in &floor.nodes {
        let Node::Junction { p } = node else {
            continue;
        };
        let cx = (p[0] as f32) * s;
        let cz = (p[1] as f32) * s;
        for (sx, sz) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let px = cx + sx * offset;
            let pz = cz + sz * offset;
            push_pillar_box(out, px, pz, half, half_world, h_world, s, PILLAR_COLOR);
        }
    }
}

struct PillarFace {
    a: [f32; 2],
    b: [f32; 2],
    normal: [f32; 3],
    tangent: [f32; 4],
}

#[expect(
    clippy::too_many_arguments,
    reason = "pillar geometry helper keeps physical world dimensions separate from scaled coords"
)]
fn push_pillar_box(
    out: &mut SubMesh,
    cx: f32,
    cz: f32,
    half: f32,
    half_world: f32,
    h_world: f32,
    s: f32,
    color: [f32; 4],
) {
    let (x0, x1) = (cx - half, cx + half);
    let (z0, z1) = (cz - half, cz + half);
    let h = h_world * s;
    let skirt_world = 14.0f32.min(h_world * 0.35);
    let skirt_h = skirt_world * s;
    let du = (2.0 * half_world) * UV_SCALE;
    let v_bot = h_world * UV_SCALE;
    let v_mid = (h_world - skirt_world) * UV_SCALE;
    let base_col = with_ao(color, 0.48);
    let lit_col = with_ao(color, 1.0);

    let faces = [
        PillarFace {
            a: [x0, z1],
            b: [x1, z1],
            normal: [0.0, 0.0, 1.0],
            tangent: [1.0, 0.0, 0.0, 1.0],
        },
        PillarFace {
            a: [x1, z0],
            b: [x0, z0],
            normal: [0.0, 0.0, -1.0],
            tangent: [-1.0, 0.0, 0.0, 1.0],
        },
        PillarFace {
            a: [x1, z1],
            b: [x1, z0],
            normal: [1.0, 0.0, 0.0],
            tangent: [0.0, 0.0, -1.0, 1.0],
        },
        PillarFace {
            a: [x0, z0],
            b: [x0, z1],
            normal: [-1.0, 0.0, 0.0],
            tangent: [0.0, 0.0, 1.0, 1.0],
        },
    ];
    for PillarFace {
        a,
        b,
        normal,
        tangent,
    } in faces
    {
        out.push_quad(
            [
                [a[0], 0.0, a[1]],
                [b[0], 0.0, b[1]],
                [b[0], skirt_h, b[1]],
                [a[0], skirt_h, a[1]],
            ],
            normal,
            tangent,
            [[0.0, v_bot], [du, v_bot], [du, v_mid], [0.0, v_mid]],
            [base_col, base_col, lit_col, lit_col],
        );
        out.push_quad(
            [
                [a[0], skirt_h, a[1]],
                [b[0], skirt_h, b[1]],
                [b[0], h, b[1]],
                [a[0], h, a[1]],
            ],
            normal,
            tangent,
            [[0.0, v_mid], [du, v_mid], [du, 0.0], [0.0, 0.0]],
            [lit_col, lit_col, lit_col, lit_col],
        );
    }
    // Top cap
    out.push_quad(
        [[x0, h, z1], [x1, h, z1], [x1, h, z0], [x0, h, z0]],
        [0.0, 1.0, 0.0],
        FLOOR_TANGENT,
        [[0.0, du], [du, du], [du, 0.0], [0.0, 0.0]],
        [lit_col, lit_col, lit_col, lit_col],
    );
}

fn build_torch_geometry(
    torches: &[TorchLight],
    s: f32,
    sconces: &mut SubMesh,
    flames: &mut SubMesh,
) {
    let up = [0.0f32, 1.0, 0.0];
    for torch in torches {
        let fwd = torch.normal;
        let right = [fwd[2], 0.0, -fwd[0]];
        let pos = torch.position;
        let wall_pt = add3(pos, scale3(fwd, -6.0 * s));

        // 1. Iron wall backplate
        let plate_c = add3(add3(wall_pt, scale3(fwd, 0.45 * s)), scale3(up, -3.5 * s));
        push_oriented_box(
            sconces,
            plate_c,
            right,
            up,
            fwd,
            [1.6 * s, 3.8 * s, 0.45 * s],
            SCONCE_COLOR,
        );

        // 2. Horizontal forged iron bracket arm
        let arm_c = add3(add3(wall_pt, scale3(fwd, 3.2 * s)), scale3(up, -3.8 * s));
        push_oriented_box(
            sconces,
            arm_c,
            right,
            up,
            fwd,
            [0.55 * s, 0.55 * s, 2.8 * s],
            SCONCE_COLOR,
        );

        // 3. Torch handle shaft
        let shaft_c = add3(pos, scale3(up, -3.1 * s));
        push_oriented_box(
            sconces,
            shaft_c,
            right,
            up,
            fwd,
            [0.75 * s, 2.7 * s, 0.75 * s],
            SCONCE_COLOR,
        );

        // 4. Flared brazier cup around the flame base
        let cup_c = add3(pos, scale3(up, -0.85 * s));
        push_oriented_box(
            sconces,
            cup_c,
            right,
            up,
            fwd,
            [1.5 * s, 0.9 * s, 1.5 * s],
            SCONCE_COLOR,
        );

        // 5. Two crossed diamond flame quads seated just above the cup
        let flame_base = add3(pos, scale3(up, -0.1 * s));
        let flame_h = 6.6 * s;
        let flame_w = 1.85 * s;
        let d1 = normalize3(add3(right, fwd));
        let d2 = normalize3(add3(right, scale3(fwd, -1.0)));
        let flame_col = [1.0, 0.78, 0.28, torch.phase];
        for axis in [d1, d2] {
            let normal = normalize3(cross3(axis, up));
            let tangent = [axis[0], axis[1], axis[2], 1.0];
            let bl = add3(flame_base, scale3(axis, -flame_w));
            let br = add3(flame_base, scale3(axis, flame_w));
            let tr = add3(br, scale3(up, flame_h));
            let tl = add3(bl, scale3(up, flame_h));
            flames.push_quad(
                [bl, br, tr, tl],
                normal,
                tangent,
                [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
                [flame_col; 4],
            );
        }
    }
}

fn push_oriented_box(
    out: &mut SubMesh,
    center: [f32; 3],
    right: [f32; 3],
    up: [f32; 3],
    fwd: [f32; 3],
    half: [f32; 3],
    color: [f32; 4],
) {
    let pt = |sx: f32, sy: f32, sz: f32| {
        add3(
            add3(
                add3(center, scale3(right, sx * half[0])),
                scale3(up, sy * half[1]),
            ),
            scale3(fwd, sz * half[2]),
        )
    };
    let uv = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
    let cols = [color; 4];

    // +fwd
    out.push_quad(
        [
            pt(-1.0, -1.0, 1.0),
            pt(1.0, -1.0, 1.0),
            pt(1.0, 1.0, 1.0),
            pt(-1.0, 1.0, 1.0),
        ],
        fwd,
        [right[0], right[1], right[2], 1.0],
        uv,
        cols,
    );
    // -fwd
    out.push_quad(
        [
            pt(1.0, -1.0, -1.0),
            pt(-1.0, -1.0, -1.0),
            pt(-1.0, 1.0, -1.0),
            pt(1.0, 1.0, -1.0),
        ],
        scale3(fwd, -1.0),
        [-right[0], -right[1], -right[2], 1.0],
        uv,
        cols,
    );
    // +right
    out.push_quad(
        [
            pt(1.0, -1.0, 1.0),
            pt(1.0, -1.0, -1.0),
            pt(1.0, 1.0, -1.0),
            pt(1.0, 1.0, 1.0),
        ],
        right,
        [-fwd[0], -fwd[1], -fwd[2], 1.0],
        uv,
        cols,
    );
    // -right
    out.push_quad(
        [
            pt(-1.0, -1.0, -1.0),
            pt(-1.0, -1.0, 1.0),
            pt(-1.0, 1.0, 1.0),
            pt(-1.0, 1.0, -1.0),
        ],
        scale3(right, -1.0),
        [fwd[0], fwd[1], fwd[2], 1.0],
        uv,
        cols,
    );
    // +up
    out.push_quad(
        [
            pt(-1.0, 1.0, 1.0),
            pt(1.0, 1.0, 1.0),
            pt(1.0, 1.0, -1.0),
            pt(-1.0, 1.0, -1.0),
        ],
        up,
        [right[0], right[1], right[2], 1.0],
        uv,
        cols,
    );
    // -up
    out.push_quad(
        [
            pt(-1.0, -1.0, -1.0),
            pt(1.0, -1.0, -1.0),
            pt(1.0, -1.0, 1.0),
            pt(-1.0, -1.0, 1.0),
        ],
        scale3(up, -1.0),
        [right[0], right[1], right[2], 1.0],
        uv,
        cols,
    );
}

fn add3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale3(a: [f32; 3], s: f32) -> [f32; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn cross3(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len <= 1e-6 {
        [0.0, 1.0, 0.0]
    } else {
        [v[0] / len, v[1] / len, v[2] / len]
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "walk path coordinates map directly to f32"
)]
fn build_walk_path(floor: &Floor, wall_h: f32, s: f32) -> Vec<[f32; 3]> {
    let eye = wall_h * 0.42;
    let mut path = Vec::new();
    for &node_id in &floor.main_path {
        let Some(node) = floor.nodes.get(node_id) else {
            continue;
        };
        let p = match node {
            Node::Room { room } => floor.rooms[*room].center,
            Node::Junction { p } => **p,
        };
        path.push([(p[0] as f32) * s, eye, (p[1] as f32) * s]);
    }
    if path.is_empty()
        && let Some(room) = floor.rooms.get(floor.origin())
    {
        path.push([
            (room.center[0] as f32) * s,
            eye,
            (room.center[1] as f32) * s,
        ]);
    }
    path
}

/// Deterministic ear-clipping triangulation for simple (including concave L and star) 2D polygons.
fn triangulate_polygon(pts: &[V]) -> Vec<[V; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let mut signed = 0.0;
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        signed += a[0] * b[1] - b[0] * a[1];
    }
    let mut idx: Vec<usize> = (0..n).collect();
    if signed < 0.0 {
        idx.reverse();
    }
    let cross2 = |a: V, b: V, c: V| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let in_tri = |p: V, a: V, b: V, c: V| {
        let c1 = cross2(a, b, p);
        let c2 = cross2(b, c, p);
        let c3 = cross2(c, a, p);
        c1 >= -1e-9 && c2 >= -1e-9 && c3 >= -1e-9
    };

    let mut tris = Vec::with_capacity(n - 2);
    let mut guard = n * n;
    while idx.len() > 3 && guard > 0 {
        guard -= 1;
        let len = idx.len();
        let mut clipped = false;
        for i in 0..len {
            let prev = idx[(i + len - 1) % len];
            let curr = idx[i];
            let next = idx[(i + 1) % len];
            let (a, b, c) = (pts[prev], pts[curr], pts[next]);
            if cross2(a, b, c) <= 1e-9 {
                continue;
            }
            let any_inside = idx.iter().copied().any(|other| {
                other != prev && other != curr && other != next && in_tri(pts[other], a, b, c)
            });
            if !any_inside {
                tris.push([a, b, c]);
                idx.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            break;
        }
    }
    if idx.len() == 3 {
        tris.push([pts[idx[0]], pts[idx[1]], pts[idx[2]]]);
    }
    tris
}
