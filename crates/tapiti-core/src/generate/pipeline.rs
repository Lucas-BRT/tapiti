//! The generation entry points.

use super::{
    BTreeMap, Block, Bx, Cancel, CandidateView, Floor, Gen, GenerationEvent, HashMap, Layout,
    Mulberry, Params, Proximity, Rand, Role, Scaffold, SpatialHash, V, add_cycles,
    add_leaf_chambers, assign_entrance_and_exit, build_rooms, build_scaffold, dir_of,
    measure_beta_max, path_rooms, room_hops, span_tree,
};

/// Generate one floor for `seed` and Λ.
///
/// # Panics
///
/// Never panics: `generate_inner` always returns `Some` when no cancellation token is supplied.
#[must_use]
#[expect(
    clippy::expect_used,
    reason = "uncancellable generation always returns Some"
)]
pub fn generate(seed: u32, p: &Params) -> Floor {
    generate_inner(seed, p, None, None).expect("only a cancelled generation gives up")
}

/// Generate one floor and report drawable geometry as it becomes available.
///
/// # Panics
///
/// Never panics: `generate_inner` always returns `Some` when no cancellation token is supplied.
#[expect(
    clippy::expect_used,
    reason = "uncancellable generation always returns Some"
)]
pub fn generate_with_progress(
    seed: u32,
    p: &Params,
    progress: &mut dyn FnMut(GenerationEvent),
) -> Floor {
    generate_inner(seed, p, Some(progress), None).expect("only a cancelled generation gives up")
}

/// Like `generate_with_progress`, but `None` when `cancel` was called before the floor was done.
///
/// A floor that is not cancelled is identical to the one `generate` draws.
pub fn generate_cancellable(
    seed: u32,
    p: &Params,
    cancel: &Cancel,
    progress: &mut dyn FnMut(GenerationEvent),
) -> Option<Floor> {
    generate_inner(seed, p, Some(progress), Some(cancel.clone()))
}

pub(super) fn report_progress(
    progress: &mut Option<&mut dyn FnMut(GenerationEvent)>,
    event: impl FnOnce() -> GenerationEvent,
) {
    if let Some(callback) = progress.as_mut() {
        (**callback)(event());
    }
}

fn log_topology_omissions(g: &mut Gen<'_>, p: &Params) {
    if !(p.entrance && p.exit_room) {
        let wanted = p.topology.requirements();
        if wanted.min_branches > 0 || wanted.min_branch_depth > 0 || wanted.min_exit_routes > 1 {
            g.log.push(
                "topology profile: side branches and independent routes need an entrance and an exit, so they are left out"
                    .to_string(),
            );
        }
    }
}

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "room indices and door limits are small non-negative counts"
)]
fn relocate_growth_exit(
    g: &mut Gen<'_>,
    p: &Params,
    start_room: usize,
    exit_room: Option<usize>,
) -> Option<usize> {
    let topology_req = p.topology_requirements();
    let exit = exit_room?;
    if p.layout != Layout::Growth || topology_req.min_exit_routes > 1 || g.rooms[exit].pinned {
        return Some(exit);
    }
    // A grown tree is shallow, so the cycles can bring the exit under `exitMinHops` of the entrance: move it to a room that is still far enough.
    let h = room_hops(&g.nodes, &g.edges, g.node_of_room[start_room]);
    if h[g.node_of_room[exit]] < f64::from(p.exit_min_hops) {
        let exit_doors = usize::try_from(p.exit_doors).unwrap_or(0);
        let far: Vec<usize> = g
            .rooms
            .iter()
            .filter(|r| {
                r.alive
                    && !r.leaf
                    && r.id != start_room
                    && r.role == Role::Plain
                    && h[g.node_of_room[r.id]] >= f64::from(p.exit_min_hops)
                    && g.degree(r.id) <= exit_doors
            })
            .map(|r| r.id)
            .collect();
        if !far.is_empty() {
            g.rooms[exit].role = Role::Plain;
            let moved = far[(g.rng.next() * far.len() as f64).floor() as usize];
            g.rooms[moved].role = Role::Exit;
            g.exit_room = moved;
            return Some(moved);
        }
    }
    Some(exit)
}

fn is_valid_leaf_spot(
    g: &Gen<'_>,
    p: &Params,
    world: Bx,
    room_index: &SpatialHash,
    max_host_dist: f64,
    b: Bx,
) -> bool {
    if b.x0 < world.x0 || b.y0 < world.y0 || b.x1 > world.x1 || b.y1 > world.y1 {
        return false;
    }
    let rect = super::Rect {
        x0: b.x0,
        y0: b.y0,
        x1: b.x1,
        y1: b.y1,
    };
    let poly = rect.as_poly();
    let bounds = super::shape_bounds(&poly);
    let clear_rooms = room_index
        .query_bounds([b.x0, b.y0], [b.x1, b.y1], 2.0 * p.gap)
        .into_iter()
        .all(|o| !super::shape_within(&g.rooms[o].shape, &poly, 2.0 * p.gap));
    if !clear_rooms {
        return false;
    }
    #[expect(
        clippy::manual_midpoint,
        reason = "plain division preserves cross-platform float determinism"
    )]
    let center = [(b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0];
    let has_host = room_index
        .query_bounds(
            [center[0] - max_host_dist, center[1] - max_host_dist],
            [center[0] + max_host_dist, center[1] + max_host_dist],
            0.0,
        )
        .into_iter()
        .any(|o| {
            let r = &g.rooms[o];
            r.alive && !r.leaf && super::dist(r.center, center) <= max_host_dist
        });
    if !has_host {
        return false;
    }
    let hits_edge = g
        .edge_index
        .query_bounds([b.x0, b.y0], [b.x1, b.y1], p.clear)
        .into_iter()
        .any(|e| {
            e < g.edges.len()
                && super::region_shape_within(&g.edges[e].region, &poly, bounds, p.clear)
        });
    if hits_edge {
        return false;
    }
    p.constraints.forbidden_zones.is_empty() || !p.constraints.shape_hits_forbidden(&poly, p.gap)
}

fn growth_leaf_spots(g: &Gen<'_>, p: &Params, world: Bx, room_index: &SpatialHash) -> Vec<Bx> {
    let (cw, ch) = (p.cell_w.max(1.0), p.cell_h.max(1.0));
    let (bw, bh) = (cw - 2.0 * p.gap, ch - 2.0 * p.gap);
    let min_side = 2.0 * (p.width / 2.0 + p.clear) + p.width;
    let max_host_dist = 2.3 * cw.max(ch);
    let box_sizes = [
        (bw, bh),
        ((bw * 0.8).max(min_side).min(bw), bh.max(min_side)),
        (min_side, min_side),
    ];
    let mut all: Vec<Bx> = Vec::new();
    let mut seen_cells: std::collections::HashSet<(i32, i32, usize)> =
        std::collections::HashSet::new();
    let quant = (bw.min(bh) * 0.25).max(1.0);
    for (scale_idx, (sw, sh)) in box_sizes.into_iter().enumerate() {
        if sw < min_side || sh < min_side {
            continue;
        }
        for room in g.rooms.iter().filter(|r| r.alive && !r.leaf) {
            for port in room.ports.iter().filter(|q| g.port_free(q)) {
                let u = dir_of(port.k);
                let perp = [-u[1], u[0]];
                #[expect(
                    clippy::manual_midpoint,
                    reason = "plain division preserves cross-platform float determinism"
                )]
                let half = (sw * u[0].abs() + sh * u[1].abs()) / 2.0;
                for extra in [0.0, 0.25 * cw, 0.55 * cw, 0.9 * cw] {
                    let reach = p.min_len + extra + half;
                    for shift in [0.0, -0.35, 0.35] {
                        let (cx, cy) = (
                            port.p[0] + u[0] * reach + perp[0] * shift * sw,
                            port.p[1] + u[1] * reach + perp[1] * shift * sh,
                        );
                        #[expect(
                            clippy::cast_possible_truncation,
                            reason = "quantized grid keys for candidate deduplication fit safely in i32"
                        )]
                        let key = (
                            (cx / quant).floor() as i32,
                            (cy / quant).floor() as i32,
                            scale_idx,
                        );
                        let b = Bx {
                            x0: cx - sw / 2.0,
                            y0: cy - sh / 2.0,
                            x1: cx + sw / 2.0,
                            y1: cy + sh / 2.0,
                        };
                        if seen_cells.insert(key)
                            && is_valid_leaf_spot(g, p, world, room_index, max_host_dist, b)
                        {
                            all.push(b);
                        }
                    }
                }
            }
        }
        let step_x = (cw * 0.4).max(1.0);
        let step_y = (ch * 0.4).max(1.0);
        let y_start = world.y0 + p.gap + sh / 2.0;
        let x_start = world.x0 + p.gap + sw / 2.0;
        let y_span = (world.y1 - p.gap - sh / 2.0 - y_start).max(0.0);
        let x_span = (world.x1 - p.gap - sw / 2.0 - x_start).max(0.0);
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss,
            reason = "grid scan step counts are small non-negative integers"
        )]
        {
            let ny = (y_span / step_y).floor() as usize;
            let nx = (x_span / step_x).floor() as usize;
            for iy in 0..=ny {
                let cy = y_start + (iy as f64) * step_y;
                for ix in 0..=nx {
                    let cx = x_start + (ix as f64) * step_x;
                    let key = (
                        (cx / quant).floor() as i32,
                        (cy / quant).floor() as i32,
                        scale_idx,
                    );
                    let b = Bx {
                        x0: cx - sw / 2.0,
                        y0: cy - sh / 2.0,
                        x1: cx + sw / 2.0,
                        y1: cy + sh / 2.0,
                    };
                    if seen_cells.insert(key)
                        && is_valid_leaf_spot(g, p, world, room_index, max_host_dist, b)
                    {
                        all.push(b);
                    }
                }
            }
        }
    }
    let stride = all.len().div_ceil(900).max(1);
    all.into_iter().step_by(stride).collect()
}

fn init_spatial_indices(g: &mut Gen<'_>, p: &Params) -> SpatialHash {
    let cell = [p.cell_w, p.cell_h]
        .into_iter()
        .filter(|v| v.is_finite())
        .map(f64::abs)
        .fold(1.0, f64::max);
    let mut room_index = SpatialHash::new(cell);
    for room in &g.rooms {
        room_index.insert_bounds(room.id, room.bounds.lo, room.bounds.hi);
    }
    g.room_grid = SpatialHash::new(cell);
    for room in &g.rooms {
        g.room_grid
            .insert_bounds(room.id, room.bounds.lo, room.bounds.hi);
    }
    g.edge_index = SpatialHash::new(cell);
    for e in &g.edges {
        g.edge_index.insert_region(e.id, &e.region);
    }
    room_index
}

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::too_many_lines,
    clippy::manual_midpoint,
    reason = "orchestration pipeline over grid indices, room counts, and deterministic arithmetic"
)]
pub(super) fn generate_inner(
    seed: u32,
    p: &Params,
    mut progress: Option<&mut dyn FnMut(GenerationEvent)>,
    cancel: Option<Cancel>,
) -> Option<Floor> {
    let mut phases: Vec<(String, f64)> = Vec::new();
    let mut t_last = crate::clock::now_ms();
    let mut lap = |name: &str| {
        let t = crate::clock::now_ms();
        phases.push((name.to_string(), t - t_last));
        t_last = t;
    };
    let mut g = Gen {
        p,
        cancel,
        rng: Mulberry(seed),
        log: Vec::new(),
        rooms: Vec::new(),
        nodes: Vec::new(),
        node_of_room: Vec::new(),
        edges: Vec::new(),
        cache: HashMap::new(),
        statics: Vec::new(),
        static_opts: Vec::new(),
        branch_opts: BTreeMap::new(),
        candidates_by_room: Vec::new(),
        no_fit: Vec::new(),
        no_cross: Vec::new(),
        exit_room: usize::MAX,
        static_index: SpatialHash::new(1.0),
        room_grid: SpatialHash::new(1.0),
        edge_index: SpatialHash::new(1.0),
    };

    /* §7.1 Scaffold: blocks on a grid, the big shapes first, then a share of the 1×1 cells dropped (the rest kept in one piece). */
    let (cols, rows, gap) = (p.cols.max(1), p.rows.max(1), p.gap);
    let Scaffold {
        blocks,
        alive,
        grid_x,
        grid_y,
        neighbors,
    } = build_scaffold(&mut g, &mut progress);
    let box_of = |b: &Block| Bx {
        x0: grid_x[b.c as usize] + gap,
        y0: grid_y[b.r as usize] + gap,
        x1: grid_x[(b.c + b.w) as usize] - gap,
        y1: grid_y[(b.r + b.h) as usize] - gap,
    };
    let live: Vec<usize> = (0..blocks.len()).filter(|i| alive[*i]).collect();
    let dropped: Vec<usize> = (0..blocks.len())
        .filter(|i| !alive[*i] && p.layout != Layout::Growth)
        .collect();

    let world = Bx {
        x0: grid_x[0],
        y0: grid_y[0],
        x1: grid_x[cols as usize],
        y1: grid_y[rows as usize],
    };
    let island_of = build_rooms(
        &mut g,
        &blocks,
        &live,
        &alive,
        &neighbors,
        &box_of,
        world,
        &mut progress,
    );
    lap("rooms");
    if g.stopped() {
        return None;
    }
    let mut room_index = init_spatial_indices(&mut g, p);

    /* §7.5.1 The spanning tree: Prim from the start, weighted by ω; the proximity graph relaxed when it gets stuck. */
    let pinned_start = g
        .rooms
        .iter()
        .find(|r| r.alive && r.pinned && r.role == Role::Entrance)
        .map(|r| r.id);
    let start_room = if let Some(id) = pinned_start {
        id
    } else if p.layout == Layout::Growth {
        0
    } else {
        (g.rng.next() * g.rooms.len() as f64).floor() as usize
    };
    let order: Vec<Proximity> = match p.proximity {
        Proximity::Rng => vec![Proximity::Rng, Proximity::Gabriel, Proximity::Near],
        Proximity::Gabriel => vec![Proximity::Gabriel, Proximity::Near],
        Proximity::Delaunay => vec![Proximity::Delaunay, Proximity::Near],
        Proximity::Near => vec![Proximity::Near],
    };
    let near_base = p.near.max(0.0);
    span_tree(
        &mut g,
        &order,
        start_room,
        &room_index,
        &mut progress,
        &mut lap,
    );
    if g.stopped() {
        return None;
    }

    let exit_room = if p.entrance {
        assign_entrance_and_exit(&mut g, start_room, p.exit_room)
    } else {
        None
    };

    // On grown floors, place leaf chambers before cycle corridors slice open pockets in half;
    // cycles and T-branches ignore `leaf` rooms so every leaf stays a true dead-end chamber.
    if p.layout == Layout::Growth && p.leaves > 0 {
        let (pre_main, _) = exit_room
            .and_then(|exit| {
                crate::topology::shortest_path(
                    g.nodes.len(),
                    &g.edges,
                    g.node_of_room[start_room],
                    g.node_of_room[exit],
                )
            })
            .unwrap_or_default();
        let pre_main_rooms = path_rooms(&g.nodes, &pre_main);
        let spot_boxes = growth_leaf_spots(&g, p, world, &room_index);
        add_leaf_chambers(
            &mut g,
            &spot_boxes,
            &pre_main,
            &pre_main_rooms,
            &mut room_index,
            &mut progress,
        );
        // Sync `g.room_grid` with the newly added leaf chambers before computing cycle candidates.
        room_index = init_spatial_indices(&mut g, p);
    }

    let (beta_max, all_pairs) =
        measure_beta_max(&mut g, &order, near_base, &island_of, &room_index);
    lap("β_max");
    if g.stopped() {
        return None;
    }
    log_topology_omissions(&mut g, p);
    let beta_target = (p.delta * f64::from(beta_max)).round() as i32;

    add_cycles(
        &mut g,
        exit_room.map(|e| (start_room, e)),
        beta_target,
        &mut progress,
    );
    lap("cycles");
    if g.stopped() {
        return None;
    }

    let exit_room = relocate_growth_exit(&mut g, p, start_room, exit_room);
    let (main_path, _) = exit_room
        .and_then(|exit| {
            crate::topology::shortest_path(
                g.nodes.len(),
                &g.edges,
                g.node_of_room[start_room],
                g.node_of_room[exit],
            )
        })
        .unwrap_or_default();
    let main_path_rooms = path_rooms(&g.nodes, &main_path);
    if p.layout != Layout::Growth {
        let spot_boxes: Vec<Bx> = dropped.iter().map(|i| box_of(&blocks[*i])).collect();
        add_leaf_chambers(
            &mut g,
            &spot_boxes,
            &main_path,
            &main_path_rooms,
            &mut room_index,
            &mut progress,
        );
    } else if p.topology_requirements().min_branches > 0
        || p.topology_requirements().min_branch_depth > 0
    {
        let spot_boxes = growth_leaf_spots(&g, p, world, &room_index);
        add_leaf_chambers(
            &mut g,
            &spot_boxes,
            &main_path,
            &main_path_rooms,
            &mut room_index,
            &mut progress,
        );
    }

    lap("leaf chambers");
    if g.stopped() {
        return None;
    }
    let dropped_centers: Vec<V> = dropped
        .iter()
        .map(|i| {
            let b = box_of(&blocks[*i]);
            [(b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0]
        })
        .collect();
    let candidates = g
        .statics
        .into_iter()
        .map(|c| CandidateView {
            a: c.a,
            b: c.b,
            pts: c.pts,
            kind: c.kind,
        })
        .collect();
    let mut floor = Floor {
        params: p.clone(),
        seed,
        rooms: g.rooms,
        nodes: g.nodes,
        edges: g.edges,
        entrance: p.entrance.then_some(start_room),
        exit: exit_room,
        main_path,
        grid_x,
        grid_y,
        beta_max,
        beta_target,
        candidates,
        pairs: all_pairs,
        dropped: dropped_centers,
        log: g.log,
        phases,
        progression: None,
    };
    if p.progression.enabled {
        floor.progression = Some(crate::progression::build_progression(&floor));
    }
    Some(floor)
}
