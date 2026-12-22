//! `LDtk` 1.5 project JSON (`.ldtk`) exporter with `IntGrid` collision and Entity layers.

use crate::{RenderError, TileOptions, floor_collision_grid};
use serde_json::{Value, json};
use tapiti_core::generate::{Floor, Role};

/// Exports `floor` as a self-contained `LDtk` JSON project with `Collisions` (`IntGrid`) and `Entities` layers.
///
/// # Errors
///
/// Returns [`RenderError`] if tile rasterization or JSON serialization fails.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    reason = "declarative LDtk 1.5 project JSON schema assembly"
)]
pub fn floor_ldtk(floor: &Floor, opts: &TileOptions) -> Result<String, RenderError> {
    let grid = floor_collision_grid(floor, opts)?;
    let tile_px = (grid.tile_size.round() as usize).max(1);
    let px_wid = grid.width * tile_px;
    let px_hei = grid.height * tile_px;
    let ox = grid.origin[0];
    let oy = grid.origin[1];

    let int_grid_csv: Vec<u32> = grid.cells.iter().map(|&c| u32::from(c)).collect();
    let mut entities: Vec<Value> = Vec::new();

    for r in floor.rooms.iter().filter(|rm| rm.alive) {
        let px_x = (r.center[0] - ox).round() as i64;
        let px_y = (r.center[1] - oy).round() as i64;
        let gx = ((r.center[0] - ox) / grid.tile_size).floor() as i64;
        let gy = ((r.center[1] - oy) / grid.tile_size).floor() as i64;
        let identifier = match r.role {
            Role::Entrance => "Entrance",
            Role::Exit => "Exit",
            Role::Plain => "Room",
        };
        let mut fields = vec![
            json!({ "__identifier": "roomId", "__type": "Int", "__value": r.id }),
            json!({ "__identifier": "shape", "__type": "String", "__value": r.cls.name() }),
            json!({ "__identifier": "leaf", "__type": "Bool", "__value": r.leaf }),
        ];
        if let Some(prog) = &floor.progression {
            if let Some(&zone) = prog.room_zone.get(r.id) {
                fields.push(json!({ "__identifier": "zone", "__type": "Int", "__value": zone }));
            }
            if let Some(&tag) = prog.room_tags.get(r.id) {
                fields.push(json!({
                    "__identifier": "tag",
                    "__type": "String",
                    "__value": format!("{tag:?}").to_lowercase()
                }));
            }
        }
        entities.push(json!({
            "__identifier": identifier,
            "__grid": [gx, gy],
            "__pivot": [0.5, 0.5],
            "px": [px_x, px_y],
            "width": (r.rect.x1 - r.rect.x0).round().max(1.0) as i64,
            "height": (r.rect.y1 - r.rect.y0).round().max(1.0) as i64,
            "fieldInstances": fields,
        }));
    }

    if let Some(prog) = &floor.progression {
        for lock in &prog.locks {
            if let Some(edge) = floor.edges.get(lock.edge_id)
                && edge.pts.len() >= 2
            {
                let mid = edge.pts.len() / 2;
                let mx = f64::midpoint(edge.pts[mid - 1][0], edge.pts[mid][0]);
                let my = f64::midpoint(edge.pts[mid - 1][1], edge.pts[mid][1]);
                let px_x = (mx - ox).round() as i64;
                let px_y = (my - oy).round() as i64;
                let gx = ((mx - ox) / grid.tile_size).floor() as i64;
                let gy = ((my - oy) / grid.tile_size).floor() as i64;
                entities.push(json!({
                    "__identifier": "Lock",
                    "__grid": [gx, gy],
                    "__pivot": [0.5, 0.5],
                    "px": [px_x, px_y],
                    "width": tile_px,
                    "height": tile_px,
                    "fieldInstances": [
                        { "__identifier": "lockId", "__type": "Int", "__value": lock.id },
                        { "__identifier": "keyRoom", "__type": "Int", "__value": lock.key_room },
                    ],
                }));
            }
        }
    }

    let project = json!({
        "jsonVersion": "1.5.3",
        "worldLayout": "Free",
        "defaultGridSize": tile_px,
        "bgColor": "#15110E",
        "defs": {
            "layers": [
                {
                    "uid": 1,
                    "identifier": "Collisions",
                    "type": "IntGrid",
                    "gridSize": tile_px,
                    "intGridValues": [
                        { "value": 1, "identifier": "Wall", "color": "#5A4E43" },
                        { "value": 2, "identifier": "Floor", "color": "#496C9A" },
                        { "value": 3, "identifier": "Corridor", "color": "#7E7266" },
                        { "value": 4, "identifier": "Door", "color": "#F2E9DC" },
                        { "value": 5, "identifier": "Entrance", "color": "#4AC26B" },
                        { "value": 6, "identifier": "Exit", "color": "#F08A3C" }
                    ]
                },
                {
                    "uid": 2,
                    "identifier": "Entities",
                    "type": "Entities",
                    "gridSize": tile_px
                }
            ],
            "entities": [
                { "uid": 10, "identifier": "Entrance", "width": tile_px, "height": tile_px, "color": "#4AC26B" },
                { "uid": 11, "identifier": "Exit", "width": tile_px, "height": tile_px, "color": "#F08A3C" },
                { "uid": 12, "identifier": "Room", "width": tile_px, "height": tile_px, "color": "#496C9A" },
                { "uid": 13, "identifier": "Lock", "width": tile_px, "height": tile_px, "color": "#F0C44D" }
            ]
        },
        "levels": [
            {
                "uid": 0,
                "identifier": format!("Tapiti_Seed_{}", floor.seed),
                "worldX": 0,
                "worldY": 0,
                "pxWid": px_wid,
                "pxHei": px_hei,
                "layerInstances": [
                    {
                        "__identifier": "Collisions",
                        "__type": "IntGrid",
                        "__cWid": grid.width,
                        "__cHei": grid.height,
                        "__gridSize": tile_px,
                        "layerDefUid": 1,
                        "pxOffsetX": 0,
                        "pxOffsetY": 0,
                        "intGridCsv": int_grid_csv
                    },
                    {
                        "__identifier": "Entities",
                        "__type": "Entities",
                        "__cWid": grid.width,
                        "__cHei": grid.height,
                        "__gridSize": tile_px,
                        "layerDefUid": 2,
                        "pxOffsetX": 0,
                        "pxOffsetY": 0,
                        "entityInstances": entities
                    }
                ]
            }
        ]
    });
    Ok(serde_json::to_string_pretty(&project)?)
}
