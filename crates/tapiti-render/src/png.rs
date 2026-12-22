//! Pure-Rust deterministic 2D PNG rasterizer for Tapiti floors.

use crate::{RenderError, Style, Theme, view_box};
use tapiti_core::generate::{Floor, Node, Role};
use tapiti_core::geom::{Shape, dir_of};
use tapiti_core::params::ShapeClass;

/// Configuration for [`floor_png`].
#[derive(Clone, Copy, Debug)]
pub struct PngOptions {
    /// Output image width in pixels (height is computed from the floor's aspect ratio).
    pub width: u32,
    /// Anti-aliasing supersample factor (`1` or `2`).
    pub supersample: u8,
}

impl Default for PngOptions {
    fn default() -> Self {
        Self {
            width: 1200,
            supersample: 2,
        }
    }
}

#[derive(Clone, Copy)]
struct Palette {
    bg: [u8; 4],
    grid: [u8; 4],
    corridor: [u8; 4],
    rect: [u8; 4],
    disc: [u8; 4],
    oct: [u8; 4],
    l_shape: [u8; 4],
    star: [u8; 4],
    stroke_plain: [u8; 4],
    stroke_entrance: [u8; 4],
    stroke_exit: [u8; 4],
    door: [u8; 4],
    junction: [u8; 4],
    forbidden: [u8; 4],
    lock: [u8; 4],
}

const fn palette(theme: Theme) -> Palette {
    match theme {
        Theme::Light => Palette {
            bg: [0xf7, 0xf1, 0xe6, 0xff],
            grid: [0xe6, 0xdc, 0xcb, 0xff],
            corridor: [0xb3, 0xa5, 0x90, 0xff],
            rect: [0x31, 0x5f, 0x96, 0xff],
            disc: [0x08, 0x7f, 0x76, 0xff],
            oct: [0x72, 0x53, 0xaf, 0xff],
            l_shape: [0xa9, 0x58, 0x12, 0xff],
            star: [0x93, 0x6c, 0x00, 0xff],
            stroke_plain: [0xe6, 0xdc, 0xcb, 0xff],
            stroke_entrance: [0x1d, 0x9a, 0x44, 0xff],
            stroke_exit: [0xd9, 0x6b, 0x13, 0xff],
            door: [0x2a, 0x21, 0x18, 0xff],
            junction: [0x2a, 0x21, 0x18, 0xff],
            forbidden: [0xc7, 0x3e, 0x36, 0x55],
            lock: [0xb8, 0x76, 0x00, 0xff],
        },
        Theme::Dark | Theme::Inherit => Palette {
            bg: [0x15, 0x11, 0x0e, 0xff],
            grid: [0x2b, 0x23, 0x1d, 0xff],
            corridor: [0x5a, 0x4e, 0x43, 0xff],
            rect: [0x49, 0x6c, 0x9a, 0xff],
            disc: [0x29, 0xa8, 0x9a, 0xff],
            oct: [0x9b, 0x78, 0xd1, 0xff],
            l_shape: [0xce, 0x84, 0x3c, 0xff],
            star: [0xd0, 0xae, 0x38, 0xff],
            stroke_plain: [0x2b, 0x23, 0x1d, 0xff],
            stroke_entrance: [0x4a, 0xc2, 0x6b, 0xff],
            stroke_exit: [0xf0, 0x8a, 0x3c, 0xff],
            door: [0xf2, 0xe9, 0xdc, 0xff],
            junction: [0xf2, 0xe9, 0xdc, 0xff],
            forbidden: [0xe0, 0x63, 0x5a, 0x55],
            lock: [0xf0, 0xc4, 0x4d, 0xff],
        },
    }
}

fn blend_pixel(dst: &mut [u8; 4], src: [u8; 4]) {
    let a = u32::from(src[3]);
    if a == 0 {
        return;
    }
    if a == 255 {
        *dst = src;
        return;
    }
    let inv = 255 - a;
    for i in 0..3 {
        let c = (u32::from(src[i]) * a + u32::from(dst[i]) * inv + 127) / 255;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "alpha-blended channel is strictly in 0..=255"
        )]
        {
            dst[i] = c as u8;
        }
    }
    dst[3] = 255;
}

fn point_seg_dist2(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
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
    qx * qx + qy * qy
}

fn shape_signed_dist(shape: &Shape, px: f64, py: f64) -> f64 {
    match shape {
        Shape::Disc { c, r } => {
            let dx = px - c[0];
            let dy = py - c[1];
            (dx * dx + dy * dy).sqrt() - *r
        }
        Shape::Poly { pts } => {
            let count = pts.len();
            if count < 3 {
                return f64::INFINITY;
            }
            let mut inside = false;
            let mut min_d2 = f64::INFINITY;
            let mut prev = count - 1;
            for curr in 0..count {
                let [xi, yi] = pts[curr];
                let [xj, yj] = pts[prev];
                if (yi > py) != (yj > py) && px < ((xj - xi) * (py - yi)) / (yj - yi) + xi {
                    inside = !inside;
                }
                let d2 = point_seg_dist2(px, py, xj, yj, xi, yi);
                if d2 < min_d2 {
                    min_d2 = d2;
                }
                prev = curr;
            }
            let dist = min_d2.sqrt();
            if inside { -dist } else { dist }
        }
    }
}

struct Raster {
    w: usize,
    h: usize,
    pixels: Vec<u8>,
    vb: [f64; 4],
    scale: f64,
}

impl Raster {
    fn new(w: usize, h: usize, vb: [f64; 4], bg: [u8; 4]) -> Self {
        let mut pixels = vec![0u8; w * h * 4];
        for px in pixels.as_chunks_mut::<4>().0 {
            px.copy_from_slice(&bg);
        }
        #[expect(
            clippy::cast_precision_loss,
            reason = "image dimensions fit well within exact f64 range"
        )]
        let scale = (w as f64) / vb[2].max(1.0);
        Self {
            w,
            h,
            pixels,
            vb,
            scale,
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "raster bounds are clamped to image dimensions"
    )]
    fn world_box_to_px(&self, x0: f64, y0: f64, x1: f64, y1: f64, pad_world: f64) -> [usize; 4] {
        let px0 = (((x0 - pad_world - self.vb[0]) * self.scale).floor() as isize)
            .clamp(0, self.w.cast_signed()) as usize;
        let py0 = (((y0 - pad_world - self.vb[1]) * self.scale).floor() as isize)
            .clamp(0, self.h.cast_signed()) as usize;
        let px1 = (((x1 + pad_world - self.vb[0]) * self.scale).ceil() as isize)
            .clamp(0, self.w.cast_signed()) as usize;
        let py1 = (((y1 + pad_world - self.vb[1]) * self.scale).ceil() as isize)
            .clamp(0, self.h.cast_signed()) as usize;
        [px0, py0, px1, py1]
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "pixel indices fit cleanly in f64"
    )]
    fn px_to_world(&self, x: usize, y: usize) -> (f64, f64) {
        (
            self.vb[0] + (x as f64 + 0.5) / self.scale,
            self.vb[1] + (y as f64 + 0.5) / self.scale,
        )
    }

    fn blend_at(&mut self, x: usize, y: usize, color: [u8; 4]) {
        let idx = (y * self.w + x) * 4;
        let mut dst = [
            self.pixels[idx],
            self.pixels[idx + 1],
            self.pixels[idx + 2],
            self.pixels[idx + 3],
        ];
        blend_pixel(&mut dst, color);
        self.pixels[idx..idx + 4].copy_from_slice(&dst);
    }

    fn draw_capsule(&mut self, a: [f64; 2], b: [f64; 2], half_w: f64, color: [u8; 4]) {
        let [x0, y0, x1, y1] = self.world_box_to_px(
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[0].max(b[0]),
            a[1].max(b[1]),
            half_w + 2.0 / self.scale,
        );
        let r2 = half_w * half_w;
        for py in y0..y1 {
            for px in x0..x1 {
                let (wx, wy) = self.px_to_world(px, py);
                if point_seg_dist2(wx, wy, a[0], a[1], b[0], b[1]) <= r2 {
                    self.blend_at(px, py, color);
                }
            }
        }
    }

    fn draw_disc(&mut self, cx: f64, cy: f64, radius: f64, color: [u8; 4]) {
        let [x0, y0, x1, y1] = self.world_box_to_px(
            cx - radius,
            cy - radius,
            cx + radius,
            cy + radius,
            2.0 / self.scale,
        );
        let r2 = radius * radius;
        for py in y0..y1 {
            for px in x0..x1 {
                let (wx, wy) = self.px_to_world(px, py);
                let dx = wx - cx;
                let dy = wy - cy;
                if dx * dx + dy * dy <= r2 {
                    self.blend_at(px, py, color);
                }
            }
        }
    }

    fn draw_shape(&mut self, shape: &Shape, fill: [u8; 4], stroke: [u8; 4], stroke_w: f64) {
        let b = tapiti_core::geom::shape_bounds(shape);
        let [x0, y0, x1, y1] = self.world_box_to_px(
            b.lo[0],
            b.lo[1],
            b.hi[0],
            b.hi[1],
            stroke_w + 2.0 / self.scale,
        );
        let half_stroke = stroke_w * 0.5;
        for py in y0..y1 {
            for px in x0..x1 {
                let (wx, wy) = self.px_to_world(px, py);
                let d = shape_signed_dist(shape, wx, wy);
                if d <= -half_stroke {
                    self.blend_at(px, py, fill);
                } else if d <= half_stroke {
                    self.blend_at(px, py, stroke);
                }
            }
        }
    }
}

/// Renders `floor` to a deterministic PNG byte buffer.
///
/// # Errors
///
/// Returns [`RenderError`] if image dimensions are invalid or PNG encoding fails.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "output image dimensions are explicitly bounded to 64..=4096 pixels"
)]
pub fn floor_png(floor: &Floor, style: &Style, opts: &PngOptions) -> Result<Vec<u8>, RenderError> {
    if opts.width < 64 || opts.width > 4096 {
        return Err(RenderError::InvalidDimensions(
            "width must be between 64 and 4096 pixels",
        ));
    }
    let ss = usize::from(opts.supersample.clamp(1, 2));
    let vb = view_box(floor, style);
    let out_w = opts.width as usize;
    let out_h = (((out_w as f64) * (vb[3] / vb[2].max(1.0))).round() as usize).clamp(64, 4096);
    let pal = palette(style.theme);
    let mut r = Raster::new(out_w * ss, out_h * ss, vb, pal.bg);

    if style.grid {
        let x0 = floor.grid_x.first().copied().unwrap_or(0.0);
        let x1 = floor.grid_x.last().copied().unwrap_or(1.0);
        let y0 = floor.grid_y.first().copied().unwrap_or(0.0);
        let y1 = floor.grid_y.last().copied().unwrap_or(1.0);
        let gw = (1.5 / r.scale).max(1.0);
        for &x in &floor.grid_x {
            r.draw_capsule([x, y0], [x, y1], gw, pal.grid);
        }
        for &y in &floor.grid_y {
            r.draw_capsule([x0, y], [x1, y], gw, pal.grid);
        }
    }

    for zone in &floor.params.constraints.forbidden_zones {
        r.draw_shape(&zone.as_poly(), pal.forbidden, pal.forbidden, 3.0);
    }

    let corr_half = (floor.params.width * 0.5).max(1.5);
    for e in &floor.edges {
        for seg in e.pts.windows(2) {
            r.draw_capsule(seg[0], seg[1], corr_half, pal.corridor);
        }
    }

    for room in floor.rooms.iter().filter(|rm| rm.alive) {
        let mut fill = match room.cls {
            ShapeClass::Rect => pal.rect,
            ShapeClass::Disc => pal.disc,
            ShapeClass::Oct => pal.oct,
            ShapeClass::L => pal.l_shape,
            ShapeClass::Star => pal.star,
        };
        if room.leaf {
            fill[3] = 170;
        }
        let stroke = match room.role {
            Role::Entrance => pal.stroke_entrance,
            Role::Exit => pal.stroke_exit,
            Role::Plain => pal.stroke_plain,
        };
        r.draw_shape(&room.shape, fill, stroke, 5.0);
    }

    for room in floor.rooms.iter().filter(|rm| rm.alive) {
        for port in &room.used {
            let k = dir_of(port.k);
            r.draw_capsule(
                port.p,
                [port.p[0] + k[0] * 14.0, port.p[1] + k[1] * 14.0],
                2.5,
                pal.door,
            );
        }
    }
    for node in &floor.nodes {
        if let Node::Junction { p } = node {
            r.draw_disc(p[0], p[1], 7.0, pal.junction);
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
                r.draw_disc(mx, my, 10.0, pal.lock);
            }
        }
    }

    let final_pixels = if ss == 2 {
        downsample_2x(&r.pixels, out_w, out_h)
    } else {
        r.pixels
    };

    let mut buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, out_w as u32, out_h as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| RenderError::Png(e.to_string()))?;
        writer
            .write_image_data(&final_pixels)
            .map_err(|e| RenderError::Png(e.to_string()))?;
    }
    Ok(buf)
}

fn downsample_2x(src: &[u8], out_w: usize, out_h: usize) -> Vec<u8> {
    let sw = out_w * 2;
    let mut dst = vec![0u8; out_w * out_h * 4];
    for y in 0..out_h {
        for x in 0..out_w {
            let idx00 = ((y * 2) * sw + (x * 2)) * 4;
            let idx10 = idx00 + 4;
            let idx01 = ((y * 2 + 1) * sw + (x * 2)) * 4;
            let idx11 = idx01 + 4;
            let out = (y * out_w + x) * 4;
            for c in 0..4 {
                let sum = u32::from(src[idx00 + c])
                    + u32::from(src[idx10 + c])
                    + u32::from(src[idx01 + c])
                    + u32::from(src[idx11 + c]);
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "average of four u8 values fits in u8"
                )]
                {
                    dst[out + c] = ((sum + 2) / 4) as u8;
                }
            }
        }
    }
    dst
}
