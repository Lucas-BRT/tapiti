//! §7.1 Scaffold: blocks on a grid, the big shapes first, then a share of the 1×1 cells dropped (the rest kept in one piece).

use super::{Block, Gen, GenerationEvent, HashSet, Rand, report_progress};

/// The grid the rooms are laid out on.
pub(super) struct Scaffold {
    pub(super) blocks: Vec<Block>,
    /// Per block: kept (`true`) or dropped to a leaf chamber's cell.
    pub(super) alive: Vec<bool>,
    pub(super) grid_x: Vec<f64>,
    pub(super) grid_y: Vec<f64>,
    /// Per block: the other blocks it shares an edge with, sorted.
    pub(super) neighbors: Vec<Vec<usize>>,
}

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    reason = "grid dimensions are small positive integers"
)]
fn place_blocks(g: &mut Gen<'_>, cols: i32, rows: i32) -> (Vec<Block>, Vec<i32>) {
    let p = g.p;
    let total = (cols * rows) as usize;
    let mut blocks: Vec<Block> = Vec::new();
    let mut owner = vec![-1i32; total];
    let cells_of = |b: &Block| -> Vec<usize> {
        (0..b.w * b.h)
            .map(|i| ((b.r + i / b.w) * cols + b.c + i % b.w) as usize)
            .collect()
    };
    let shapes: [(i32, i32); 5] = [(2, 1), (1, 2), (2, 2), (3, 2), (2, 3)];
    let (mut tries, mut made, mut used) = (0, 0, 0);
    while tries < p.big * 12 && made < p.big {
        tries += 1;
        let (w, h) = shapes[(g.rng.next() * shapes.len() as f64).floor() as usize];
        let block = Block {
            c: (g.rng.next() * f64::from(cols)).floor() as i32,
            r: (g.rng.next() * f64::from(rows)).floor() as i32,
            w,
            h,
        };
        let fits = block.c + block.w <= cols
            && block.r + block.h <= rows
            && cells_of(&block).iter().all(|c| owner[*c] < 0);
        if !fits || f64::from(used + w * h) > total as f64 * 0.45 {
            continue;
        }
        blocks.push(block);
        for c in cells_of(&block) {
            owner[c] = (blocks.len() - 1) as i32;
        }
        made += 1;
        used += w * h;
    }
    for (c, slot) in owner.iter_mut().enumerate().take(total) {
        if *slot < 0 {
            let b = Block {
                c: c as i32 % cols,
                r: c as i32 / cols,
                w: 1,
                h: 1,
            };
            blocks.push(b);
            *slot = (blocks.len() - 1) as i32;
        }
    }
    (blocks, owner)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    reason = "grid coordinates and block indices are small non-negative integers"
)]
fn block_neighbors(blocks: &[Block], owner: &[i32], cols: i32, rows: i32) -> Vec<Vec<usize>> {
    let cells_of = |b: &Block| -> Vec<usize> {
        (0..b.w * b.h)
            .map(|i| ((b.r + i / b.w) * cols + b.c + i % b.w) as usize)
            .collect()
    };
    (0..blocks.len())
        .map(|i| {
            let mut out: Vec<usize> = Vec::new();
            for cell in cells_of(&blocks[i]) {
                let (c, r) = (cell as i32 % cols, cell as i32 / cols);
                for (dc, dr) in [(0, -1), (1, 0), (0, 1), (-1, 0)] {
                    if c + dc < 0 || r + dr < 0 || c + dc >= cols || r + dr >= rows {
                        continue;
                    }
                    let o = owner[((r + dr) * cols + c + dc) as usize] as usize;
                    if o != i && !out.contains(&o) {
                        out.push(o);
                    }
                }
            }
            out.sort_unstable();
            out
        })
        .collect()
}

fn build_grid_lines(g: &mut Gen<'_>, cols: i32, rows: i32) -> (Vec<f64>, Vec<f64>) {
    let p = g.p;
    let (cell_w, cell_h, gap) = (p.cell_w, p.cell_h, p.gap);
    let mut grid_x: Vec<f64> = (0..=cols).map(|i| f64::from(i) * cell_w).collect();
    let mut grid_y: Vec<f64> = (0..=rows).map(|i| f64::from(i) * cell_h).collect();
    let requested_jitter = p.layout_jitter.clamp(0.0, 0.45);
    let minimum_cell_span = 2.0 * gap + 2.0 * (p.width / 2.0 + p.clear) + p.width;
    let jitter_limit = [cell_w, cell_h].into_iter().fold(0.45f64, |limit, span| {
        if span > 0.0 {
            limit.min(((span - minimum_cell_span) / (2.0 * span)).max(0.0))
        } else {
            0.0
        }
    });
    let jitter = requested_jitter.min(jitter_limit);
    if jitter + 1e-9 < requested_jitter {
        g.log.push(format!(
            "layout jitter limited to {jitter:.3} (requested {requested_jitter:.3}) to preserve minimum room size"
        ));
    }
    if jitter > 0.0 {
        let cols_u = usize::try_from(cols).unwrap_or(0);
        let rows_u = usize::try_from(rows).unwrap_or(0);
        for x in grid_x.iter_mut().take(cols_u).skip(1) {
            *x += (g.rng.next() * 2.0 - 1.0) * cell_w * jitter;
        }
        for y in grid_y.iter_mut().take(rows_u).skip(1) {
            *y += (g.rng.next() * 2.0 - 1.0) * cell_h * jitter;
        }
    }
    (grid_x, grid_y)
}

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "grid cell count and drop count are small non-negative values"
)]
pub(super) fn build_scaffold(
    g: &mut Gen<'_>,
    progress: &mut Option<&mut dyn FnMut(GenerationEvent)>,
) -> Scaffold {
    let p = g.p;
    let (cols, rows) = (p.cols.max(1), p.rows.max(1));
    let total = (cols * rows) as usize;
    let (blocks, owner) = place_blocks(g, cols, rows);
    let neighbors = block_neighbors(&blocks, &owner, cols, rows);
    let mut alive = vec![true; blocks.len()];
    let whole = |alive: &[bool]| -> bool {
        let Some(first) = alive.iter().position(|a| *a) else {
            return false;
        };
        let mut seen = HashSet::from([first]);
        let mut todo = vec![first];
        let mut i = 0;
        while i < todo.len() {
            for &n in &neighbors[todo[i]] {
                if alive[n] && seen.insert(n) {
                    todo.push(n);
                }
            }
            i += 1;
        }
        seen.len() == alive.iter().filter(|a| **a).count()
    };
    let mut smalls: Vec<usize> = (0..blocks.len())
        .filter(|i| blocks[*i].w * blocks[*i].h == 1)
        .collect();
    for i in (1..smalls.len()).rev() {
        let j = (g.rng.next() * (i + 1) as f64).floor() as usize;
        smalls.swap(i, j);
    }
    let mut to_drop = (total as f64 * p.drop).floor() as i32;
    for &i in &smalls {
        if to_drop <= 0 {
            break;
        }
        alive[i] = false;
        if whole(&alive) {
            to_drop -= 1;
        } else {
            alive[i] = true;
        }
    }
    let (grid_x, grid_y) = build_grid_lines(g, cols, rows);
    report_progress(progress, || GenerationEvent::Layout {
        grid_x: grid_x.clone(),
        grid_y: grid_y.clone(),
        corridor_width: p.width,
    });
    Scaffold {
        blocks,
        alive,
        grid_x,
        grid_y,
        neighbors,
    }
}
