//! Human-readable labels, JSON path utilities, and map viewport helpers.

use crate::host::GeneratedPayload;
use serde_json::{Map, Value};
use tapiti_core::generate::Role;
use tapiti_core::params::Size;

#[must_use]
pub fn translate_violation(message: &str) -> String {
    if let Some((code, detail)) = message.split_once(' ') {
        let meaning = match code {
            "V1" => "room reach",
            "V2" => "distance and collisions",
            "V3" => "doors",
            "V4" => "corridor geometry",
            "V5" => "entrance and exit",
            "V6" => "progression",
            "V7" => "progression solvability",
            "V8" => "floor constraints",
            "T1" | "T2" | "T3" | "T4" | "T5" => "topology requirement",
            _ => "model rule",
        };
        format!("{meaning}: {detail}")
    } else {
        message.to_string()
    }
}

#[must_use]
pub fn translate_log(message: &str) -> String {
    if let Some(value) = message.strip_prefix("tree stuck: near ") {
        return format!("The search widened the connection radius to {value}.");
    }
    if let Some(value) = message.strip_prefix("layout jitter limited to ") {
        return format!("Grid irregularity was limited to {value}.");
    }
    message.to_string()
}

#[must_use]
pub fn class_label(class: &str) -> &str {
    match class {
        "rect" => "Rectangular",
        "disc" => "Circular",
        "oct" => "Octagonal",
        "L" => "L shape",
        "star" => "Truncated stars",
        _ => class,
    }
}

#[must_use]
pub fn json_value_text(value: &Value) -> String {
    match value {
        Value::String(value) => value.clone(),
        Value::Null => String::new(),
        _ => value.to_string(),
    }
}

#[must_use]
pub fn get_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.split('.').try_fold(value, |value, key| value.get(key))
}

pub fn set_path(value: &mut Value, path: &str, next: Value) {
    let mut parts = path.split('.').peekable();
    let mut cursor = value;
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            if let Some(object) = cursor.as_object_mut() {
                object.insert(part.to_string(), next);
            }
            return;
        }
        let Some(object) = cursor.as_object_mut() else {
            return;
        };
        cursor = object
            .entry(part.to_string())
            .or_insert_with(|| Value::Object(Map::new()));
    }
}

#[must_use]
pub fn view_box(min: [f64; 2], max: [f64; 2], zoom: f64, pan: [f64; 2]) -> (f64, f64, f64, f64) {
    let width = (max[0] - min[0]).max(1.0);
    let height = (max[1] - min[1]).max(1.0);
    let margin = width.max(height) * 0.035;
    let width = margin.mul_add(2.0, width) / zoom.max(0.05);
    let height = margin.mul_add(2.0, height) / zoom.max(0.05);
    let center_x = f64::midpoint(min[0], max[0]) + pan[0];
    let center_y = f64::midpoint(min[1], max[1]) + pan[1];
    (
        center_x - width / 2.0,
        center_y - height / 2.0,
        width,
        height,
    )
}

#[must_use]
pub fn summary(map: &GeneratedPayload) -> String {
    let m = &map.metrics;
    let validity = if map.violations.is_empty() {
        "valid"
    } else {
        "with violations"
    };
    let warnings = if map.violations.is_empty() {
        String::new()
    } else {
        format!("\nWarnings: {}", map.violations.join("; "))
    };
    format!(
        "{size} size · seed {seed} · {validity} · one floor generated in {ms:.1} ms (metrics {metrics_ms:.1} ms, 3D mesh {mesh_ms:.1} ms) · {draws} attempt(s)\n{rooms} rooms · {edges} corridors · β={beta} · δ={delta:.2} · {routes} routes to the exit\n{phases}{warnings}",
        size = size_label(map.size),
        seed = map.seed,
        ms = map.timings.generation,
        metrics_ms = map.timings.metrics,
        mesh_ms = map.timings.mesh,
        draws = map.draws,
        rooms = m.rooms,
        edges = m.edges,
        beta = m.beta,
        delta = m.delta,
        routes = m
            .routes_to_exit
            .map_or_else(|| "no".to_string(), |n| n.to_string()),
        phases = map.phases,
    )
}

#[must_use]
pub const fn role_label(role: Role) -> &'static str {
    match role {
        Role::Entrance => "entrance",
        Role::Exit => "exit",
        Role::Plain => "plain",
    }
}

#[must_use]
pub const fn size_label(size: Size) -> &'static str {
    ["Small", "Medium", "Large", "Huge"][size as usize]
}

#[must_use]
pub fn size_from_name(name: &str) -> Option<Size> {
    let lower = name.trim().to_ascii_lowercase();
    Size::ALL
        .into_iter()
        .find(|s| size_label(*s).to_ascii_lowercase() == lower)
}

#[must_use]
pub fn size_description(size: Size) -> String {
    let (cols, rows) = size.grid();
    format!(
        "{} grid of {cols} × {rows} blocks. Every other parameter keeps its default.",
        size_label(size)
    )
}
