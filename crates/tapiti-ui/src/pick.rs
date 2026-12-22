//! Picking on the 2D floor plan: which room, junction, or corridor lies under the pointer.

use crate::format::{class_label, role_label};
use tapiti_core::generate::{Floor, Node, Room};
use tapiti_core::geom::{Shape, dist};

#[must_use]
pub fn point_in_shape(shape: &Shape, point: [f64; 2]) -> bool {
    match shape {
        Shape::Disc { c, r } => dist(*c, point) <= *r,
        Shape::Poly { pts } => {
            let mut inside = false;
            let mut j = pts.len().saturating_sub(1);
            for i in 0..pts.len() {
                let [xi, yi] = pts[i];
                let [xj, yj] = pts[j];
                let crosses = (yi > point[1]) != (yj > point[1])
                    && point[0] < (xj - xi) * (point[1] - yi) / (yj - yi) + xi;
                if crosses {
                    inside = !inside;
                }
                j = i;
            }
            inside
        }
    }
}

/// Returns the alive room under world-space `point`, if any.
#[must_use]
pub fn room_at(floor: &Floor, point: [f64; 2]) -> Option<&Room> {
    floor
        .rooms
        .iter()
        .rev()
        .find(|r| r.alive && point_in_shape(&r.shape, point))
}

fn distance_to_segment(point: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let length2 = dy.mul_add(dy, dx * dx);
    let t = if length2 == 0.0 {
        0.0
    } else {
        ((point[1] - a[1]).mul_add(dy, (point[0] - a[0]) * dx) / length2).clamp(0.0, 1.0)
    };
    dist(point, [dx.mul_add(t, a[0]), dy.mul_add(t, a[1])])
}

fn node_label(floor: &Floor, node: usize) -> String {
    match floor.nodes.get(node) {
        Some(Node::Junction { .. }) => "junction".into(),
        Some(Node::Room { room }) => format!("room #{id}", id = floor.rooms[*room].id),
        None => "point".into(),
    }
}

#[must_use]
pub fn map_object_at(floor: &Floor, point: [f64; 2], zoom: f64) -> String {
    for room in floor.rooms.iter().rev() {
        if room.alive && point_in_shape(&room.shape, point) {
            let kind = if room.leaf { "leaf chamber" } else { "room" };
            return format!(
                "{kind} · {role} · Room #{id} ({class}) · {area:.0} px² · doors {used}/{possible}",
                kind = kind,
                role = role_label(room.role),
                id = room.id,
                class = class_label(room.cls.name()),
                area = room.area,
                used = room.used.len(),
                possible = room.ports.len(),
            );
        }
    }
    for (id, node) in floor.nodes.iter().enumerate() {
        if let Node::Junction { p } = node
            && dist(**p, point) <= (8.0 / zoom.max(0.1)).max(6.0)
        {
            let degree = floor
                .edges
                .iter()
                .filter(|edge| edge.u == id || edge.v == id)
                .count();
            return format!(
                "Corridor junction · {degree} arms · ({x:.0}, {y:.0} px)",
                x = p[0],
                y = p[1]
            );
        }
    }
    for edge in &floor.edges {
        if edge.pts.windows(2).any(|segment| {
            distance_to_segment(point, segment[0], segment[1])
                <= floor.params.width / 2.0 + 5.0 / zoom.max(0.1)
        }) {
            let length = edge
                .pts
                .windows(2)
                .map(|segment| dist(segment[0], segment[1]))
                .sum::<f64>();
            return format!(
                "Corridor #{id} ({from} – {to}) · {n} segment(s) · {length:.0} px",
                id = edge.id,
                from = node_label(floor, edge.u),
                to = node_label(floor, edge.v),
                n = edge.pts.len().saturating_sub(1),
                length = length
            );
        }
    }
    String::new()
}
