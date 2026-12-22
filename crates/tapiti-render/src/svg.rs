//! SVG rendering of a generated floor. The output is a plain `String`, so the same floor can be inlined in a page, saved as a file
//! (README, docs, social cards) or compared in a test: the same seed and parameters always give the same bytes.
//!
//! Shapes carry CSS classes (`room c-rect`, `corridor`, …) and a `--d` custom property with the room's distance in rooms from the entrance,
//! so a page can colour them with its own tokens and reveal the floor outwards from the entrance with a staggered animation.

use std::fmt::Write;
use tapiti_core::generate::{Floor, Node, Role, room_hops};
use tapiti_core::geom::{Shape, V, dir_of};
use tapiti_core::progression::RoomTag;

/// How colours reach the SVG.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    /// Classes only: the surrounding page styles the shapes (see [`CLASS_NAMES`]). Meant for inlining.
    Inherit,
    /// A `<style>` for a dark background, so the file renders on its own.
    Dark,
    /// A `<style>` for a light background, so the file renders on its own.
    Light,
}

#[derive(Clone, Debug)]
pub struct Style {
    pub theme: Theme,
    /// Draw the grid lines of the scaffold.
    pub grid: bool,
    /// Write `#id` on each room.
    pub labels: bool,
    /// Margin around the floor, in world units, as a fraction of the larger side.
    pub margin: f64,
    /// Accessible name of the figure; defaults to an English description with the seed.
    pub label: Option<String>,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            theme: Theme::Inherit,
            grid: false,
            labels: false,
            margin: 0.03,
            label: None,
        }
    }
}

/// Every class the renderer can emit, for pages that style an inlined SVG.
pub const CLASS_NAMES: &[&str] = &[
    "tapiti-floor",
    "grid",
    "forbidden",
    "corridor",
    "room",
    "leaf",
    "pinned",
    "c-rect",
    "c-disc",
    "c-oct",
    "c-L",
    "c-star",
    "r-entrance",
    "r-exit",
    "r-plain",
    "junction",
    "door",
    "lock",
    "tag",
    "label",
];

fn n(v: f64) -> String {
    let s = format!("{v:.1}");
    s.strip_suffix(".0").map(str::to_owned).unwrap_or(s)
}

const fn role_class(role: Role) -> &'static str {
    match role {
        Role::Entrance => "r-entrance",
        Role::Exit => "r-exit",
        Role::Plain => "r-plain",
    }
}

fn class_class(name: &str) -> &'static str {
    match name {
        "disc" => "c-disc",
        "oct" => "c-oct",
        "L" => "c-L",
        "star" => "c-star",
        _ => "c-rect",
    }
}

fn points(pts: &[V]) -> String {
    let mut out = String::new();
    for (i, p) in pts.iter().enumerate() {
        let _ = write!(
            out,
            "{}{} {}",
            if i == 0 { "M" } else { "L" },
            n(p[0]),
            n(p[1])
        );
    }
    out
}

const fn theme_css(theme: Theme) -> &'static str {
    match theme {
        Theme::Inherit => "",
        Theme::Dark => concat!(
            ".tapiti-floor{background:#15110e}.grid{stroke:#2b231d}.forbidden{fill:#b8423922;stroke:#e0635a;stroke-dasharray:8 6}",
            ".corridor{stroke:#5a4e43}.room{stroke-width:4}.pinned{stroke-dasharray:6 3}",
            ".c-rect{fill:#496c9a}.c-disc{fill:#29a89a}.c-oct{fill:#9b78d1}.c-L{fill:#ce843c}.c-star{fill:#d0ae38}",
            ".r-plain{stroke:#2b231d}.r-entrance{stroke:#4ac26b}.r-exit{stroke:#f08a3c}",
            ".junction{fill:#f2e9dc;stroke:#15110e}.door{stroke:#f2e9dc}.lock{fill:#f0c44d;stroke:#15110e}.tag{fill:#f2e9dc}.label{fill:#fff}"
        ),
        Theme::Light => concat!(
            ".tapiti-floor{background:#f7f1e6}.grid{stroke:#e6dccb}.forbidden{fill:#c73e361c;stroke:#b8382f;stroke-dasharray:8 6}",
            ".corridor{stroke:#b3a590}.room{stroke-width:4}.pinned{stroke-dasharray:6 3}",
            ".c-rect{fill:#315f96}.c-disc{fill:#087f76}.c-oct{fill:#7253af}.c-L{fill:#a95812}.c-star{fill:#936c00}",
            ".r-plain{stroke:#e6dccb}.r-entrance{stroke:#1d9a44}.r-exit{stroke:#d96b13}",
            ".junction{fill:#2a2118;stroke:#f7f1e6}.door{stroke:#2a2118}.lock{fill:#b87600;stroke:#f7f1e6}.tag{fill:#2a2118}.label{fill:#fff}"
        ),
    }
}

/// The `viewBox` of the SVG of `d`, as `[x, y, width, height]` in world units (the floor plus the margin).
///
/// Pages that draw over the SVG (a minimap, a position marker) use it to turn world coordinates into percentages.
#[must_use]
pub fn view_box(d: &Floor, style: &Style) -> [f64; 4] {
    let (x0, x1) = (
        d.grid_x.first().copied().unwrap_or(0.0),
        d.grid_x.last().copied().unwrap_or(1.0),
    );
    let (y0, y1) = (
        d.grid_y.first().copied().unwrap_or(0.0),
        d.grid_y.last().copied().unwrap_or(1.0),
    );
    let (w, h) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
    let m = w.max(h) * style.margin;
    [x0 - m, y0 - m, 2.0f64.mul_add(m, w), 2.0f64.mul_add(m, h)]
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "hop distance is checked to be finite and non-negative"
)]
fn hop_of_node(hops: &[f64], node: usize) -> usize {
    let v = hops.get(node).copied().unwrap_or(0.0);
    if v.is_finite() && v >= 0.0 {
        v as usize
    } else {
        0
    }
}

fn write_rooms(out: &mut String, d: &Floor, hops: &[f64]) {
    for r in d.rooms.iter().filter(|r| r.alive) {
        let class = format!(
            "room {} {}{}{}",
            class_class(r.cls.name()),
            role_class(r.role),
            if r.leaf { " leaf" } else { "" },
            if r.pinned { " pinned" } else { "" }
        );
        let d_attr = hop_of_node(
            hops,
            d.nodes
                .iter()
                .position(|nd| matches!(nd, Node::Room { room } if *room == r.id))
                .unwrap_or(0),
        );
        let opacity = if r.leaf { "0.65" } else { "0.92" };
        match &r.shape {
            Shape::Disc { c, r: radius } => {
                let _ = write!(
                    out,
                    r#"<circle class="{class}" style="--d:{d_attr}" fill-opacity="{opacity}" cx="{}" cy="{}" r="{}"/>"#,
                    n(c[0]),
                    n(c[1]),
                    n(*radius)
                );
            }
            Shape::Poly { pts } => {
                let _ = write!(
                    out,
                    r#"<path class="{class}" style="--d:{d_attr}" fill-opacity="{opacity}" d="{}Z"/>"#,
                    points(pts)
                );
            }
        }
    }
}

fn write_progression(out: &mut String, d: &Floor, size: f64) {
    let Some(prog) = &d.progression else {
        return;
    };
    for lock in &prog.locks {
        let Some(edge) = d.edges.get(lock.edge_id) else {
            continue;
        };
        if edge.pts.len() < 2 {
            continue;
        }
        let mid_idx = edge.pts.len() / 2;
        let a = edge.pts[mid_idx - 1];
        let b = edge.pts[mid_idx];
        let mx = f64::midpoint(a[0], b[0]);
        let my = f64::midpoint(a[1], b[1]);
        let _ = write!(
            out,
            r#"<circle class="lock" stroke-width="2" cx="{}" cy="{}" r="10"/>"#,
            n(mx),
            n(my)
        );
    }
    for (rid, &tag) in prog.room_tags.iter().enumerate() {
        let label = match tag {
            RoomTag::Boss => "B",
            RoomTag::Treasure => "T",
            RoomTag::Key => "K",
            RoomTag::Hub => "H",
            RoomTag::Safe => "S",
            RoomTag::Standard | RoomTag::Entrance | RoomTag::Exit => continue,
        };
        if let Some(r) = d.rooms.get(rid).filter(|r| r.alive) {
            let _ = write!(
                out,
                r#"<text class="tag" text-anchor="middle" dominant-baseline="central" font-size="{}" x="{}" y="{}">{label}</text>"#,
                n(size * 0.9),
                n(r.center[0]),
                n(r.center[1] + size * 1.15)
            );
        }
    }
}

fn write_doors_junctions_labels(out: &mut String, d: &Floor, style: &Style, w: f64, h: f64) {
    for r in d.rooms.iter().filter(|r| r.alive) {
        for port in &r.used {
            let k = dir_of(port.k);
            let _ = write!(
                out,
                r#"<path class="door" fill="none" stroke-width="5" d="M{} {}L{} {}"/>"#,
                n(port.p[0]),
                n(port.p[1]),
                n(k[0].mul_add(14.0, port.p[0])),
                n(k[1].mul_add(14.0, port.p[1]))
            );
        }
    }
    for node in &d.nodes {
        if let Node::Junction { p } = node {
            let _ = write!(
                out,
                r#"<circle class="junction" stroke-width="2" cx="{}" cy="{}" r="7"/>"#,
                n(p[0]),
                n(p[1])
            );
        }
    }
    let size = (w.max(h) / 60.0).max(10.0);
    if style.labels {
        for r in d.rooms.iter().filter(|r| r.alive) {
            let _ = write!(
                out,
                r#"<text class="label" text-anchor="middle" dominant-baseline="central" font-size="{}" x="{}" y="{}">#{}</text>"#,
                n(size),
                n(r.center[0]),
                n(r.center[1]),
                r.id
            );
        }
    }
    write_progression(out, d, size);
}

/// Renders `d` as a standalone `<svg>` element.
#[must_use]
pub fn floor_svg(d: &Floor, style: &Style) -> String {
    let (x0, x1) = (
        d.grid_x.first().copied().unwrap_or(0.0),
        d.grid_x.last().copied().unwrap_or(1.0),
    );
    let (y0, y1) = (
        d.grid_y.first().copied().unwrap_or(0.0),
        d.grid_y.last().copied().unwrap_or(1.0),
    );
    let (w, h) = ((x1 - x0).max(1.0), (y1 - y0).max(1.0));
    let hops = room_hops(&d.nodes, &d.edges, d.origin());
    let vb = view_box(d, style);

    let mut out = String::with_capacity(32 * 1024);
    let _ = write!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" class="tapiti-floor" viewBox="{} {} {} {}" role="img" aria-label="{}">"#,
        n(vb[0]),
        n(vb[1]),
        n(vb[2]),
        n(vb[3]),
        style
            .label
            .clone()
            .unwrap_or_else(|| format!("Tapiti floor, seed {}", d.seed))
            .replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
    );
    let css = theme_css(style.theme);
    if !css.is_empty() {
        let _ = write!(out, "<style>{css}</style>");
    }
    if style.grid {
        out.push_str(r#"<path class="grid" fill="none" stroke-width="2" d=""#);
        for &x in &d.grid_x {
            let _ = write!(out, "M{} {}L{} {}", n(x), n(y0), n(x), n(y1));
        }
        for &y in &d.grid_y {
            let _ = write!(out, "M{} {}L{} {}", n(x0), n(y), n(x1), n(y));
        }
        out.push_str(r#""/>"#);
    }
    for zone in &d.params.constraints.forbidden_zones {
        let _ = write!(
            out,
            r#"<rect class="forbidden" stroke-width="3" x="{}" y="{}" width="{}" height="{}"/>"#,
            n(zone.x0),
            n(zone.y0),
            n(zone.x1 - zone.x0),
            n(zone.y1 - zone.y0)
        );
    }
    let width = d.params.width.max(2.0);
    for e in &d.edges {
        let _ = write!(
            out,
            r#"<path class="corridor" style="--d:{}" fill="none" stroke-width="{}" stroke-linecap="round" stroke-linejoin="round" d="{}"/>"#,
            hop_of_node(&hops, e.u).max(hop_of_node(&hops, e.v)),
            n(width),
            points(&e.pts)
        );
    }
    write_rooms(&mut out, d, &hops);
    write_doors_junctions_labels(&mut out, d, style, w, h);
    out.push_str("</svg>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use tapiti_core::{
        generate::generate,
        params::{Size, rich_of_size},
    };

    fn svg(seed: u32, style: &Style) -> String {
        floor_svg(&generate(seed, &rich_of_size(Size::Medium)), style)
    }

    #[test]
    fn the_view_box_is_the_one_the_svg_declares() {
        let floor = generate(5, &rich_of_size(Size::Medium));
        let [x, y, width, height] = view_box(&floor, &Style::default());
        let svg = floor_svg(&floor, &Style::default());
        assert!(
            svg.contains(&format!(
                "viewBox=\"{} {} {} {}\"",
                n(x),
                n(y),
                n(width),
                n(height)
            )),
            "{svg:.200}"
        );
    }

    #[test]
    fn same_seed_gives_the_same_bytes() {
        let style = Style {
            theme: Theme::Dark,
            grid: true,
            labels: true,
            ..Style::default()
        };
        assert_eq!(svg(7, &style), svg(7, &style));
        assert_ne!(svg(7, &style), svg(8, &style));
        let named = Style {
            label: Some("A \"floor\"".into()),
            ..Style::default()
        };
        assert!(svg(7, &named).contains("aria-label=\"A &quot;floor&quot;\""));
    }

    #[test]
    fn draws_rooms_corridors_and_a_viewbox() {
        let s = svg(3, &Style::default());
        assert!(s.starts_with("<svg ") && s.ends_with("</svg>"));
        assert!(s.contains("viewBox=\""));
        assert!(s.matches("class=\"room ").count() >= 5, "rooms");
        assert!(s.contains("class=\"corridor"), "corridors");
        assert!(
            s.contains("r-entrance") && s.contains("r-exit"),
            "entrance and exit"
        );
        assert!(
            !s.contains("<style>"),
            "inherit theme leaves colours to the page"
        );
    }

    #[test]
    fn standalone_themes_embed_their_colours() {
        assert!(
            svg(
                3,
                &Style {
                    theme: Theme::Dark,
                    ..Style::default()
                }
            )
            .contains("<style>")
        );
        assert!(
            svg(
                3,
                &Style {
                    theme: Theme::Light,
                    ..Style::default()
                }
            )
            .contains("#f7f1e6")
        );
    }

    #[test]
    fn every_emitted_class_is_documented() {
        let mut p = rich_of_size(Size::Medium);
        p.progression.enabled = true;
        let s = floor_svg(
            &generate(11, &p),
            &Style {
                grid: true,
                labels: true,
                ..Style::default()
            },
        );
        for part in s.split("class=\"").skip(1) {
            let classes = part.split('"').next().expect("closing quote");
            for c in classes.split(' ') {
                assert!(CLASS_NAMES.contains(&c), "undocumented class {c}");
            }
        }
    }
}
