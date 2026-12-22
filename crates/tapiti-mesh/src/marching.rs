//! Marching Squares iso-contour extraction, orientation, and Douglas-Peucker simplification.

use crate::sdf::{CELL, SignedField, point_segment};
use std::collections::HashMap;

pub(crate) const SIMPLIFY: f64 = 1.5;

#[expect(
    clippy::cast_precision_loss,
    reason = "contour coordinates convert small grid indices to f64"
)]
fn crossing_point(field: &SignedField, cell: f64, id: usize) -> [f64; 2] {
    let nx = field.nx;
    let values = &field.values;
    let vertical = (id & 1) == 1;
    let idx = id >> 1;
    let row = idx / nx;
    let col = idx - row * nx;
    let val_a = f64::from(values[row * nx + col]);
    let val_b = if vertical {
        f64::from(values[(row + 1) * nx + col])
    } else {
        f64::from(values[row * nx + col + 1])
    };
    let denom = val_a - val_b;
    let frac = if denom.abs() > 1e-12 {
        val_a / denom
    } else {
        0.5
    };
    if vertical {
        [
            field.ox + (col as f64) * cell,
            field.oy + (row as f64 + frac) * cell,
        ]
    } else {
        [
            field.ox + (col as f64 + frac) * cell,
            field.oy + (row as f64) * cell,
        ]
    }
}

fn collect_marching_segments(field: &SignedField) -> Vec<[usize; 2]> {
    let nx = field.nx;
    let ny = field.ny;
    let values = &field.values;
    let h_edge = |col: usize, row: usize| 2 * (row * nx + col);
    let v_edge = |col: usize, row: usize| 2 * (row * nx + col) + 1;
    let mut segments: Vec<[usize; 2]> = Vec::new();
    for row in 0..ny.saturating_sub(1) {
        for col in 0..nx.saturating_sub(1) {
            let tl = values[row * nx + col];
            let tr = values[row * nx + col + 1];
            let br = values[(row + 1) * nx + col + 1];
            let bl = values[(row + 1) * nx + col];
            let code = u8::from(tl > 0.0)
                | (u8::from(tr > 0.0) << 1)
                | (u8::from(br > 0.0) << 2)
                | (u8::from(bl > 0.0) << 3);
            if code == 0 || code == 15 {
                continue;
            }
            let top = h_edge(col, row);
            let bottom = h_edge(col, row + 1);
            let left = v_edge(col, row);
            let right = v_edge(col + 1, row);
            match code {
                1 | 14 => segments.push([left, top]),
                2 | 13 => segments.push([top, right]),
                3 | 12 => segments.push([left, right]),
                4 | 11 => segments.push([right, bottom]),
                6 | 9 => segments.push([top, bottom]),
                7 | 8 => segments.push([left, bottom]),
                5 => {
                    let inside = (tl + tr + br + bl) * 0.25 > 0.0;
                    if inside {
                        segments.push([top, right]);
                        segments.push([left, bottom]);
                    } else {
                        segments.push([left, top]);
                        segments.push([right, bottom]);
                    }
                }
                10 => {
                    let inside = (tl + tr + br + bl) * 0.25 > 0.0;
                    if inside {
                        segments.push([left, top]);
                        segments.push([right, bottom]);
                    } else {
                        segments.push([top, right]);
                        segments.push([left, bottom]);
                    }
                }
                _ => {}
            }
        }
    }
    segments
}

pub(crate) fn extract_contours(field: &SignedField, cell_size: f64) -> Vec<Vec<[f64; 2]>> {
    let cell = cell_size.max(2.0);
    let segments = collect_marching_segments(field);
    let mut by_edge: HashMap<usize, Vec<usize>> = HashMap::new();
    for (idx, &[a, b]) in segments.iter().enumerate() {
        by_edge.entry(a).or_default().push(idx);
        by_edge.entry(b).or_default().push(idx);
    }

    let mut used = vec![false; segments.len()];
    let mut loops: Vec<Vec<[f64; 2]>> = Vec::new();
    for first in 0..segments.len() {
        if used[first] {
            continue;
        }
        let mut ids = Vec::new();
        let mut cur = first;
        let mut from = segments[first][0];
        loop {
            used[cur] = true;
            let [a, b] = segments[cur];
            let to = if a == from { b } else { a };
            ids.push(from);
            from = to;
            let next = by_edge
                .get(&to)
                .and_then(|list| list.iter().copied().find(|&m| !used[m]));
            if let Some(m) = next {
                cur = m;
            } else {
                break;
            }
        }
        if ids.len() >= 3 {
            let raw: Vec<[f64; 2]> = ids
                .into_iter()
                .map(|id| crossing_point(field, cell, id))
                .collect();
            let oriented_loop = orient_loop(field, raw);
            let simplified = simplify_loop(&oriented_loop, SIMPLIFY);
            if simplified.len() >= 3 {
                loops.push(simplified);
            }
        }
    }
    loops
}

/// Orients a loop so the interior floor lies on the `(-dy, dx)` side of each directed segment.
#[expect(
    clippy::manual_midpoint,
    reason = "plain float arithmetic preserves cross-platform determinism"
)]
fn orient_loop(field: &SignedField, mut loop_pts: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    if loop_pts.len() < 2 {
        return loop_pts;
    }
    let a = loop_pts[0];
    let b = loop_pts[1];
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let len = (dx * dx + dy * dy).sqrt();
    let inv = if len > 1e-12 { 1.0 / len } else { 1.0 };
    let mx = (a[0] + b[0]) / 2.0 + (-dy * inv) * CELL * 0.6;
    let my = (a[1] + b[1]) / 2.0 + (dx * inv) * CELL * 0.6;
    if field.value_at(mx, my) <= 0.0 {
        loop_pts.reverse();
    }
    loop_pts
}

fn simplify_chain(points: &[[f64; 2]], tolerance: f64) -> Vec<[f64; 2]> {
    let n = points.len();
    if n < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0usize, n - 1)];
    while let Some((lo, hi)) = stack.pop() {
        let mut worst = -1.0;
        let mut at = 0usize;
        for i in (lo + 1)..hi {
            let d = point_segment(
                points[i][0],
                points[i][1],
                points[lo][0],
                points[lo][1],
                points[hi][0],
                points[hi][1],
            );
            if d > worst {
                worst = d;
                at = i;
            }
        }
        if worst > tolerance {
            keep[at] = true;
            stack.push((lo, at));
            stack.push((at, hi));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(&pt, k)| k.then_some(pt))
        .collect()
}

fn simplify_loop(loop_pts: &[[f64; 2]], tolerance: f64) -> Vec<[f64; 2]> {
    let n = loop_pts.len();
    if n < 4 {
        return loop_pts.to_vec();
    }
    let mut far = 0usize;
    let mut best = -1.0;
    for (i, pt) in loop_pts.iter().enumerate().skip(1) {
        let dx = pt[0] - loop_pts[0][0];
        let dy = pt[1] - loop_pts[0][1];
        let d2 = dx * dx + dy * dy;
        if d2 > best {
            best = d2;
            far = i;
        }
    }
    if far == 0 {
        return loop_pts.to_vec();
    }
    let first_half = simplify_chain(&loop_pts[..=far], tolerance);
    let mut tail = loop_pts[far..].to_vec();
    tail.push(loop_pts[0]);
    let second_half = simplify_chain(&tail, tolerance);
    let mut out = first_half;
    if second_half.len() > 2 {
        out.extend_from_slice(&second_half[1..(second_half.len() - 1)]);
    }
    out
}
