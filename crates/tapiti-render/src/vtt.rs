//! Universal VTT (`.dd2vtt` v0.3) exporter for tabletop RPG platforms
//! (Foundry VTT, Roll20, Owlbear Rodeo, Fantasy Grounds).
//!
//! Embeds a deterministic PNG floor map in Base64 along with dynamic lighting wall
//! contours (`line_of_sight`), door `portals`, and warm torch `lights`.

use crate::{PngOptions, RenderError, Style, floor_png, view_box};
use serde_json::{Value, json};
use tapiti_core::generate::Floor;
use tapiti_core::geom::dir_of;

/// Exports a [`Floor`] as a Universal VTT (`.dd2vtt`) JSON document.
///
/// `wall_contours` are closed world-space polylines (typically `FloorMesh::contours`),
/// and `torch_positions` are world-space `(x, y)` coordinates of wall torches.
///
/// # Errors
/// Returns [`RenderError`] if PNG rasterization or JSON serialization fails.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "VTT pixels_per_grid is derived from bounded PNG width and world view_box"
)]
pub fn floor_dd2vtt(
    floor: &Floor,
    style: &Style,
    png_opts: &PngOptions,
    wall_contours: &[Vec<[f64; 2]>],
    torch_positions: &[[f64; 2]],
) -> Result<String, RenderError> {
    let png_bytes = floor_png(floor, style, png_opts)?;
    let vb = view_box(floor, style);
    let cell_world = floor.params.width.max(16.0);
    let out_w = f64::from(png_opts.width);
    let ppg = ((out_w * (cell_world / vb[2].max(1.0))).round() as u32).max(16);
    let scale = (out_w / vb[2].max(1.0)) / f64::from(ppg);

    let to_grid = |p: [f64; 2]| {
        json!({
            "x": round3((p[0] - vb[0]) * scale),
            "y": round3((p[1] - vb[1]) * scale),
        })
    };

    let line_of_sight: Vec<Vec<Value>> = wall_contours
        .iter()
        .filter(|loop_pts| loop_pts.len() >= 3)
        .map(|loop_pts| {
            let mut ring: Vec<Value> = loop_pts.iter().copied().map(to_grid).collect();
            if let Some(&first) = loop_pts.first() {
                ring.push(to_grid(first));
            }
            ring
        })
        .collect();

    let half_door = floor.params.width * 0.45;
    let mut portals = Vec::new();
    for room in floor.rooms.iter().filter(|r| r.alive) {
        for port in &room.used {
            let d = dir_of(port.k);
            let perp = [-d[1] * half_door, d[0] * half_door];
            let p0 = [port.p[0] - perp[0], port.p[1] - perp[1]];
            let p1 = [port.p[0] + perp[0], port.p[1] + perp[1]];
            let angle = d[1].atan2(d[0]);
            portals.push(json!({
                "position": to_grid(port.p),
                "bounds": [to_grid(p0), to_grid(p1)],
                "rotation": round3(angle),
                "closed": true,
                "freestanding": false,
            }));
        }
    }

    let lights: Vec<Value> = torch_positions
        .iter()
        .map(|&pos| {
            json!({
                "position": to_grid(pos),
                "range": 4.5,
                "intensity": 1.15,
                "color": "ffff9f43",
                "shadows": true,
            })
        })
        .collect();

    let doc = json!({
        "format": 0.3,
        "resolution": {
            "map_origin": { "x": 0, "y": 0 },
            "map_size": {
                "x": round3(vb[2] * scale),
                "y": round3(vb[3] * scale),
            },
            "pixels_per_grid": ppg,
        },
        "line_of_sight": line_of_sight,
        "objects_line_of_sight": [],
        "portals": portals,
        "environment": {
            "baked_lighting": false,
            "ambient_light": "ff383c48",
        },
        "lights": lights,
        "image": base64_std_encode(&png_bytes),
    });
    Ok(serde_json::to_string(&doc)?)
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

fn base64_std_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let (chunks, rem) = input.as_chunks::<3>();
    for c in chunks {
        let n = (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2]);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
    }
    match rem {
        [a] => {
            let n = u32::from(*a) << 16;
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push_str("==");
        }
        [a, b] => {
            let n = (u32::from(*a) << 16) | (u32::from(*b) << 8);
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}
