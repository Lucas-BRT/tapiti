//! Tiled JSON Map Format (`.tmj` 1.10) exporter.

use crate::{CellKind, RenderError, TileOptions, floor_collision_grid};
use serde_json::{Value, json};
use tapiti_core::generate::Floor;

/// Exports `floor` as a Tiled `.tmj` JSON map with `Ground` / `Walls` tile layers and `Objects` metadata layer.
///
/// # Errors
///
/// Returns [`RenderError`] if tile rasterization or JSON serialization fails.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    reason = "declarative Tiled 1.10 JSON map schema assembly"
)]
pub fn floor_tiled_tmj(floor: &Floor, opts: &TileOptions) -> Result<String, RenderError> {
    let grid = floor_collision_grid(floor, opts)?;
    let tile_px = (grid.tile_size.round() as u32).max(1);
    let ground: Vec<u32> = grid
        .cells
        .iter()
        .map(|&c| {
            if c == CellKind::Wall as u8 || c == CellKind::Void as u8 {
                0
            } else {
                u32::from(c)
            }
        })
        .collect();
    let walls: Vec<u32> = grid
        .cells
        .iter()
        .map(|&c| {
            if c == CellKind::Wall as u8 {
                CellKind::Wall.tile_id()
            } else {
                0
            }
        })
        .collect();

    let mut objects: Vec<Value> = Vec::new();
    let mut next_id = 1u32;
    let ox = grid.origin[0];
    let oy = grid.origin[1];

    for r in floor.rooms.iter().filter(|rm| rm.alive) {
        let mut props = vec![
            json!({ "name": "roomId", "type": "int", "value": r.id }),
            json!({ "name": "shape", "type": "string", "value": r.cls.name() }),
            json!({ "name": "role", "type": "string", "value": format!("{:?}", r.role).to_lowercase() }),
            json!({ "name": "leaf", "type": "bool", "value": r.leaf }),
        ];
        if let Some(prog) = &floor.progression {
            if let Some(&zone) = prog.room_zone.get(r.id) {
                props.push(json!({ "name": "zone", "type": "int", "value": zone }));
            }
            if let Some(&tag) = prog.room_tags.get(r.id) {
                props.push(json!({ "name": "tag", "type": "string", "value": format!("{tag:?}").to_lowercase() }));
            }
        }
        objects.push(json!({
            "id": next_id,
            "name": format!("room_{}", r.id),
            "type": "Room",
            "x": r.rect.x0 - ox,
            "y": r.rect.y0 - oy,
            "width": (r.rect.x1 - r.rect.x0).max(1.0),
            "height": (r.rect.y1 - r.rect.y0).max(1.0),
            "visible": true,
            "properties": props,
        }));
        next_id += 1;

        for port in &r.used {
            objects.push(json!({
                "id": next_id,
                "name": format!("door_{}_{}", r.id, port.k),
                "type": "Door",
                "point": true,
                "x": port.p[0] - ox,
                "y": port.p[1] - oy,
                "width": 0,
                "height": 0,
                "visible": true,
            }));
            next_id += 1;
        }
    }

    if let Some(prog) = &floor.progression {
        for lock in &prog.locks {
            if let Some(edge) = floor.edges.get(lock.edge_id)
                && edge.pts.len() >= 2
            {
                let mid = edge.pts.len() / 2;
                let mx = f64::midpoint(edge.pts[mid - 1][0], edge.pts[mid][0]);
                let my = f64::midpoint(edge.pts[mid - 1][1], edge.pts[mid][1]);
                objects.push(json!({
                    "id": next_id,
                    "name": format!("lock_{}", lock.id),
                    "type": "Lock",
                    "point": true,
                    "x": mx - ox,
                    "y": my - oy,
                    "width": 0,
                    "height": 0,
                    "visible": true,
                    "properties": [
                        { "name": "lockId", "type": "int", "value": lock.id },
                        { "name": "keyRoom", "type": "int", "value": lock.key_room },
                        { "name": "edgeId", "type": "int", "value": lock.edge_id },
                    ],
                }));
                next_id += 1;
            }
        }
    }

    let tmj = json!({
        "compressionlevel": -1,
        "height": grid.height,
        "infinite": false,
        "layers": [
            {
                "data": ground,
                "height": grid.height,
                "id": 1,
                "name": "Ground",
                "opacity": 1,
                "type": "tilelayer",
                "visible": true,
                "width": grid.width,
                "x": 0,
                "y": 0
            },
            {
                "data": walls,
                "height": grid.height,
                "id": 2,
                "name": "Walls",
                "opacity": 1,
                "type": "tilelayer",
                "visible": true,
                "width": grid.width,
                "x": 0,
                "y": 0
            },
            {
                "draworder": "topdown",
                "id": 3,
                "name": "Objects",
                "objects": objects,
                "opacity": 1,
                "type": "objectgroup",
                "visible": true,
                "x": 0,
                "y": 0
            }
        ],
        "nextlayerid": 4,
        "nextobjectid": next_id,
        "orientation": "orthogonal",
        "properties": [
            { "name": "tapitiSeed", "type": "int", "value": floor.seed },
            { "name": "tapitiVersion", "type": "string", "value": env!("CARGO_PKG_VERSION") },
        ],
        "renderorder": "right-down",
        "tiledversion": "1.10.2",
        "tileheight": tile_px,
        "tilesets": [
            {
                "columns": 6,
                "firstgid": 1,
                "name": "tapiti_cells",
                "tilecount": 6,
                "tileheight": tile_px,
                "tilewidth": tile_px,
                "tiles": [
                    { "id": 0, "type": "Wall" },
                    { "id": 1, "type": "Floor" },
                    { "id": 2, "type": "Corridor" },
                    { "id": 3, "type": "Door" },
                    { "id": 4, "type": "Entrance" },
                    { "id": 5, "type": "Exit" }
                ]
            }
        ],
        "tilewidth": tile_px,
        "type": "map",
        "version": "1.10",
        "width": grid.width
    });
    Ok(serde_json::to_string_pretty(&tmj)?)
}
