//! Hardware-accelerated 2D dungeon map painter built on GPUI `canvas()` and `PathBuilder`.

use crate::format::{class_label, role_label, view_box};
use crate::theme::MapPalette;
use gpui_kit::{
    App, Bounds, Hsla, PathBuilder, Pixels, Point, SharedString, TextAlign, TextRun, Window, point,
    px, quad, size,
};
use tapiti_core::generate::{Floor, Node, Role};
use tapiti_core::geom::{Shape, dir_of};
use tapiti_core::progression::RoomTag;

#[expect(clippy::struct_excessive_bools, reason = "UI map overlay toggle flags")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Overlays {
    pub cells: bool,
    pub labels: bool,
    pub ports: bool,
    pub pairs: bool,
    pub candidates: bool,
    pub legend: bool,
}

impl Default for Overlays {
    fn default() -> Self {
        Self {
            cells: true,
            labels: true,
            ports: false,
            pairs: false,
            candidates: false,
            legend: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MapTool {
    #[default]
    Inspect,
    PinRoom,
    ForbiddenZone,
}

/// Progressive in-flight floor state while a slow generation is running.
#[derive(Default, Debug, Clone)]
pub struct BuildingMap {
    pub seed: u32,
    pub draw: u32,
    pub grid_x: Vec<f64>,
    pub grid_y: Vec<f64>,
    pub corridor_width: f64,
    pub rooms: Vec<Shape>,
    pub edges: Vec<Vec<[f64; 2]>>,
    pub connections: usize,
}

impl BuildingMap {
    #[must_use]
    pub const fn has_layout(&self) -> bool {
        self.grid_x.len() >= 2 && self.grid_y.len() >= 2
    }

    #[must_use]
    pub fn bounds(&self) -> Option<([f64; 2], [f64; 2])> {
        Some((
            [*self.grid_x.first()?, *self.grid_y.first()?],
            [*self.grid_x.last()?, *self.grid_y.last()?],
        ))
    }
}

/// World-to-screen transform for the 2D floor canvas.
#[derive(Clone, Copy, Debug)]
pub struct Xf {
    bounds: Bounds<Pixels>,
    pub scale: f32,
    ox: f32,
    oy: f32,
    vx: f64,
    vy: f64,
}

impl Xf {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "world-to-screen transform renders in GPUI f32 pixel coordinates"
    )]
    #[must_use]
    pub fn new(
        bounds: Bounds<Pixels>,
        min: [f64; 2],
        max: [f64; 2],
        zoom: f64,
        pan: [f64; 2],
    ) -> Self {
        let bw = f64::from(f32::from(bounds.size.width)).max(1.0);
        let bh = f64::from(f32::from(bounds.size.height)).max(1.0);
        let (vx, vy, width, height) = view_box(min, max, zoom, pan);
        let scale = (bw / width).min(bh / height);
        Self {
            bounds,
            scale: scale as f32,
            ox: (width.mul_add(-scale, bw) / 2.0) as f32,
            oy: (height.mul_add(-scale, bh) / 2.0) as f32,
            vx,
            vy,
        }
    }

    #[must_use]
    pub const fn bounds(&self) -> Bounds<Pixels> {
        self.bounds
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "GPUI screen coordinates are f32 pixels"
    )]
    #[must_use]
    pub fn pt(&self, p: [f64; 2]) -> Point<Pixels> {
        let bx = f32::from(self.bounds.origin.x);
        let by = f32::from(self.bounds.origin.y);
        point(
            px(bx + self.ox + ((p[0] - self.vx) * f64::from(self.scale)) as f32),
            px(by + self.oy + ((p[1] - self.vy) * f64::from(self.scale)) as f32),
        )
    }

    #[must_use]
    pub fn to_world(&self, s: Point<Pixels>) -> [f64; 2] {
        let scale = f64::from(self.scale).max(1e-6);
        let bx = f32::from(self.bounds.origin.x);
        let by = f32::from(self.bounds.origin.y);
        [
            self.vx + f64::from(f32::from(s.x) - bx - self.ox) / scale,
            self.vy + f64::from(f32::from(s.y) - by - self.oy) / scale,
        ]
    }
}

fn alpha(mut c: Hsla, factor: f32) -> Hsla {
    c.a *= factor;
    c
}

fn circle_points(center: Point<Pixels>, radius: f32, segments: usize) -> Vec<Point<Pixels>> {
    let cx = f32::from(center.x);
    let cy = f32::from(center.y);
    #[expect(clippy::cast_precision_loss, reason = "circle segment count is <= 48")]
    let denom = segments as f32;
    (0..segments)
        .map(|i| {
            #[expect(clippy::cast_precision_loss, reason = "segment index <= 48")]
            let t = (i as f32) / denom * std::f32::consts::TAU;
            point(
                px(radius.mul_add(t.cos(), cx)),
                px(radius.mul_add(t.sin(), cy)),
            )
        })
        .collect()
}

fn paint_circle(
    window: &mut Window,
    center: Point<Pixels>,
    radius: f32,
    fill: Option<Hsla>,
    stroke: Option<(Hsla, f32, bool)>,
) {
    let pts = circle_points(center, radius.max(0.5), 32);
    if let Some(color) = fill {
        let mut b = PathBuilder::fill();
        b.add_polygon(&pts, true);
        if let Ok(path) = b.build() {
            window.paint_path(path, color);
        }
    }
    if let Some((color, width, dashed)) = stroke {
        let mut b = PathBuilder::stroke(px(width.max(1.0)));
        if dashed {
            b = b.dash_array(&[px(width * 3.0), px(width * 2.0)]);
        }
        b.add_polygon(&pts, true);
        if let Ok(path) = b.build() {
            window.paint_path(path, color);
        }
    }
}

fn paint_polyline(
    window: &mut Window,
    xf: &Xf,
    points: &[[f64; 2]],
    color: Hsla,
    width: f32,
    dashed: bool,
) {
    if points.len() < 2 {
        return;
    }
    let width = (width * xf.scale).max(1.0);
    let screen: Vec<Point<Pixels>> = points.iter().map(|p| xf.pt(*p)).collect();
    let mut b = PathBuilder::stroke(px(width));
    if dashed {
        b = b.dash_array(&[px(width * 3.0), px(width * 2.0)]);
    }
    b.add_polygon(&screen, false);
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
    if !dashed && width > 2.5 {
        let r = width * 0.5;
        for &p in &screen {
            paint_circle(window, p, r, Some(color), None);
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "screen-space disc radius fits in f32"
)]
fn paint_room_shape(
    window: &mut Window,
    xf: &Xf,
    shape: &Shape,
    fill: Option<Hsla>,
    stroke: Hsla,
    width: f32,
    dashed: bool,
) {
    let width = (width * xf.scale).max(1.0);
    match shape {
        Shape::Disc { c, r } => {
            paint_circle(
                window,
                xf.pt(*c),
                *r as f32 * xf.scale,
                fill,
                Some((stroke, width, dashed)),
            );
        }
        Shape::Poly { pts } => {
            if pts.len() < 3 {
                return;
            }
            let screen: Vec<Point<Pixels>> = pts.iter().map(|p| xf.pt(*p)).collect();
            if let Some(color) = fill {
                let mut b = PathBuilder::fill();
                b.add_polygon(&screen, true);
                if let Ok(path) = b.build() {
                    window.paint_path(path, color);
                }
            }
            let mut b = PathBuilder::stroke(px(width));
            if dashed {
                b = b.dash_array(&[px(width * 3.0), px(width * 2.0)]);
            }
            b.add_polygon(&screen, true);
            if let Ok(path) = b.build() {
                window.paint_path(path, stroke);
            }
        }
    }
}

fn paint_grid(window: &mut Window, xf: &Xf, grid_x: &[f64], grid_y: &[f64], color: Hsla) {
    let (Some(&y0), Some(&y1), Some(&x0), Some(&x1)) =
        (grid_y.first(), grid_y.last(), grid_x.first(), grid_x.last())
    else {
        return;
    };
    let mut b = PathBuilder::stroke(px(1.0));
    for &x in grid_x {
        b.move_to(xf.pt([x, y0]));
        b.line_to(xf.pt([x, y1]));
    }
    for &y in grid_y {
        b.move_to(xf.pt([x0, y]));
        b.line_to(xf.pt([x1, y]));
    }
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

fn paint_centered_text(
    window: &mut Window,
    cx: &mut App,
    text: &str,
    center: Point<Pixels>,
    font_size: f32,
    color: Hsla,
) {
    let text_shared: SharedString = text.to_string().into();
    let style = window.text_style();
    let run = TextRun {
        len: text_shared.len(),
        font: style.font(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let fs = px(font_size);
    let shaped = window
        .text_system()
        .shape_line(text_shared, fs, &[run], None);
    let origin = point(
        center.x - shaped.width * 0.5,
        center.y - px(font_size * 0.6),
    );
    let _ = shaped.paint(
        origin,
        px(font_size * 1.2),
        TextAlign::Left,
        None,
        window,
        cx,
    );
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "corridor width fits in f32 pixels"
)]
pub fn paint_building(
    window: &mut Window,
    xf: &Xf,
    building: &BuildingMap,
    overlays: Overlays,
    pal: &MapPalette,
) {
    if overlays.cells {
        paint_grid(window, xf, &building.grid_x, &building.grid_y, pal.grid);
    }
    for pts in &building.edges {
        paint_polyline(
            window,
            xf,
            pts,
            pal.corridor,
            building.corridor_width.max(2.0) as f32,
            false,
        );
    }
    for shape in &building.rooms {
        paint_room_shape(
            window,
            xf,
            shape,
            Some(alpha(pal.shape("rect"), 0.9)),
            pal.grid,
            4.0,
            false,
        );
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "corridor width fits in f32 pixels"
)]
pub fn paint_floor(
    window: &mut Window,
    cx: &mut App,
    xf: &Xf,
    floor: &Floor,
    overlays: Overlays,
    pal: &MapPalette,
) {
    if overlays.cells {
        paint_grid(window, xf, &floor.grid_x, &floor.grid_y, pal.grid);
    }
    for zone in &floor.params.constraints.forbidden_zones {
        let p0 = xf.pt([zone.x0, zone.y0]);
        let p1 = xf.pt([zone.x1, zone.y1]);
        let ring = [p0, point(p1.x, p0.y), p1, point(p0.x, p1.y)];
        let mut fill = PathBuilder::fill();
        fill.add_polygon(&ring, true);
        if let Ok(path) = fill.build() {
            window.paint_path(path, alpha(pal.danger, 0.16));
        }
        let mut stroke = PathBuilder::stroke(px(2.0)).dash_array(&[px(6.0), px(4.0)]);
        stroke.add_polygon(&ring, true);
        if let Ok(path) = stroke.build() {
            window.paint_path(path, alpha(pal.danger, 0.85));
        }
    }
    if overlays.pairs {
        for [a, b] in &floor.pairs {
            if let (Some(first), Some(second)) = (floor.rooms.get(*a), floor.rooms.get(*b)) {
                let mut pb = PathBuilder::stroke(px(2.0)).dash_array(&[px(8.0), px(7.0)]);
                pb.move_to(xf.pt(first.center));
                pb.line_to(xf.pt(second.center));
                if let Ok(path) = pb.build() {
                    window.paint_path(path, alpha(pal.accent, 0.6));
                }
            }
        }
    }
    if overlays.candidates {
        for cand in &floor.candidates {
            paint_polyline(window, xf, &cand.pts, alpha(pal.accent, 0.45), 5.0, false);
        }
    }
    for edge in &floor.edges {
        paint_polyline(
            window,
            xf,
            &edge.pts,
            pal.corridor,
            floor.params.width.max(2.0) as f32,
            false,
        );
    }
    for room in &floor.rooms {
        if room.alive {
            let a = if room.leaf { 0.65 } else { 0.92 };
            let stroke_color = if room.pinned {
                pal.pinned_gold
            } else {
                pal.role(room.role)
            };
            let stroke_width = if room.pinned { 6.0 } else { 4.0 };
            paint_room_shape(
                window,
                xf,
                &room.shape,
                Some(alpha(pal.shape(room.cls.name()), a)),
                stroke_color,
                stroke_width,
                room.pinned,
            );
        } else {
            paint_room_shape(window, xf, &room.shape, None, pal.danger, 3.0, true);
        }
    }
    paint_floor_details(window, cx, xf, floor, overlays, pal);
}

fn paint_floor_details(
    window: &mut Window,
    cx: &mut App,
    xf: &Xf,
    floor: &Floor,
    overlays: Overlays,
    pal: &MapPalette,
) {
    if overlays.ports {
        for room in &floor.rooms {
            for port in &room.ports {
                let half = (4.0 * xf.scale).max(1.5);
                let p = xf.pt(port.p);
                window.paint_quad(quad(
                    Bounds::new(
                        point(p.x - px(half), p.y - px(half)),
                        size(px(half * 2.0), px(half * 2.0)),
                    ),
                    px(0.0),
                    alpha(pal.ink, 0.5),
                    px(0.0),
                    gpui_kit::transparent_black(),
                    gpui_kit::BorderStyle::Solid,
                ));
            }
        }
    }
    for room in &floor.rooms {
        for port in &room.used {
            let d = dir_of(port.k);
            paint_polyline(
                window,
                xf,
                &[
                    port.p,
                    [d[0].mul_add(14.0, port.p[0]), d[1].mul_add(14.0, port.p[1])],
                ],
                pal.ink,
                5.0,
                false,
            );
        }
    }
    for node in &floor.nodes {
        if let Node::Junction { p } = node {
            paint_circle(
                window,
                xf.pt(**p),
                (7.0 * xf.scale).max(2.5),
                Some(pal.ink),
                Some((pal.background, 1.5, false)),
            );
        }
    }
    paint_progression_and_labels(window, cx, xf, floor, overlays, pal);
}

fn paint_progression_and_labels(
    window: &mut Window,
    cx: &mut App,
    xf: &Xf,
    floor: &Floor,
    overlays: Overlays,
    pal: &MapPalette,
) {
    if let Some(prog) = &floor.progression {
        for lock in &prog.locks {
            if let Some(edge) = floor.edges.iter().find(|e| e.id == lock.edge_id)
                && edge.pts.len() >= 2
            {
                let mid = edge.pts[edge.pts.len() / 2];
                let center = xf.pt(mid);
                let radius = (9.0 * xf.scale).clamp(5.0, 14.0);
                paint_circle(
                    window,
                    center,
                    radius,
                    Some(pal.pinned_gold),
                    Some((pal.background, 1.5, false)),
                );
                if radius >= 7.0 {
                    paint_centered_text(
                        window,
                        cx,
                        "L",
                        center,
                        (radius * 1.15).clamp(8.0, 14.0),
                        gpui_kit::rgb(0x001a_1610).into(),
                    );
                }
            }
        }
    }
    if overlays.labels {
        let font_px = (18.0 * xf.scale).round();
        if font_px >= 6.0 {
            let clamped = font_px.clamp(9.0, 32.0);
            for room in floor.rooms.iter().filter(|r| r.alive) {
                let role = if room.role == Role::Plain {
                    String::new()
                } else {
                    format!(" · {}", role_label(room.role))
                };
                let tag = floor
                    .progression
                    .as_ref()
                    .and_then(|p| p.room_tags.get(room.id).copied())
                    .and_then(|t| match t {
                        RoomTag::Boss => Some(" [B]"),
                        RoomTag::Treasure => Some(" [T]"),
                        RoomTag::Key => Some(" [K]"),
                        RoomTag::Hub => Some(" [H]"),
                        RoomTag::Safe => Some(" [S]"),
                        RoomTag::Standard | RoomTag::Entrance | RoomTag::Exit => None,
                    })
                    .unwrap_or("");
                let full = format!(
                    "#{} {}{}{}",
                    room.id,
                    class_label(room.cls.name()),
                    role,
                    tag
                );
                let text = if font_px < 12.0 {
                    format!("#{}{}", room.id, tag)
                } else {
                    full
                };
                paint_centered_text(
                    window,
                    cx,
                    &text,
                    xf.pt(room.center),
                    clamped,
                    MapPalette::on_room(),
                );
            }
        }
    }
}

pub fn paint_forbid_preview(
    window: &mut Window,
    xf: &Xf,
    a: [f64; 2],
    b: [f64; 2],
    pal: &MapPalette,
) {
    let p0 = xf.pt(a);
    let p1 = xf.pt(b);
    let ring = [p0, point(p1.x, p0.y), p1, point(p0.x, p1.y)];
    let mut fill = PathBuilder::fill();
    fill.add_polygon(&ring, true);
    if let Ok(path) = fill.build() {
        window.paint_path(path, alpha(pal.danger, 0.22));
    }
    let mut stroke = PathBuilder::stroke(px(2.0));
    stroke.add_polygon(&ring, true);
    if let Ok(path) = stroke.build() {
        window.paint_path(path, pal.danger);
    }
}

/// Paints a compact 2D HUD minimap for the 3D viewport showing rooms, corridors, entrance/exit,
/// and the live camera position + viewing cone.
#[expect(
    clippy::cast_possible_truncation,
    reason = "corridor width in minimap coordinates fits in f32"
)]
pub fn paint_minimap(
    window: &mut Window,
    xf: &Xf,
    floor: &Floor,
    cam_world: [f64; 2],
    look_yaw: f32,
    is_walk: bool,
    pal: &MapPalette,
) {
    let cw = (floor.params.width as f32).max(4.0);
    for edge in &floor.edges {
        paint_polyline(window, xf, &edge.pts, pal.corridor, cw, false);
    }
    for room in floor.rooms.iter().filter(|r| r.alive) {
        let fill = match room.role {
            Role::Entrance => alpha(pal.success, 0.88),
            Role::Exit => alpha(pal.warning, 0.88),
            Role::Plain => alpha(
                pal.shape(room.cls.name()),
                if room.leaf { 0.45 } else { 0.72 },
            ),
        };
        paint_room_shape(window, xf, &room.shape, Some(fill), pal.grid, 1.0, false);
    }

    // Viewing cone + camera dot
    let cam_pt = xf.pt(cam_world);
    if is_walk {
        let cone_len = 22.0f32;
        let half_fov = 0.46f32;
        let left_a = look_yaw - half_fov;
        let right_a = look_yaw + half_fov;
        let p_left = point(
            cam_pt.x + px(left_a.cos() * cone_len),
            cam_pt.y + px(left_a.sin() * cone_len),
        );
        let p_right = point(
            cam_pt.x + px(right_a.cos() * cone_len),
            cam_pt.y + px(right_a.sin() * cone_len),
        );
        let mut cone = PathBuilder::fill();
        cone.add_polygon(&[cam_pt, p_left, p_right], true);
        if let Ok(path) = cone.build() {
            window.paint_path(path, alpha(pal.accent, 0.38));
        }
    }
    paint_circle(
        window,
        cam_pt,
        4.2,
        Some(pal.accent),
        Some((MapPalette::on_room(), 1.5, false)),
    );
}
