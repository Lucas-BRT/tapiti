//! §7.2 Shape classes (weights by block size, a Potts model for the homophily, then the caps) and the room fitted in each block.

use super::{
    Block, Bx, CLASSES, Gen, GenerationEvent, HashMap, Layout, Node, Rect, Role, Room, ShapeClass,
    area_of, centroid, fit, grow_rooms, ports_of, report_progress, shape_bounds, shape_within,
};

#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "neighbor counts and non-negative shape quotas fit safely in usize/f64"
)]
fn assign_classes(
    g: &mut Gen<'_>,
    blocks: &[Block],
    live: &[usize],
    alive: &[bool],
    neighbors: &[Vec<usize>],
) -> HashMap<usize, usize> {
    let p = g.p;
    let weight_of = |c: ShapeClass, cells: i32| {
        if c == ShapeClass::Star && cells < p.star_cells {
            0.0
        } else {
            p.weights.get(c).max(0.0)
        }
    };
    let mut cls: HashMap<usize, usize> = HashMap::new();
    for &i in live {
        let cells = blocks[i].w * blocks[i].h;
        let ws: Vec<f64> = CLASSES.iter().map(|c| weight_of(*c, cells)).collect();
        let k = g.pick_class(&ws);
        cls.insert(i, k);
    }
    if p.homophily != 0.0 {
        for _sweep in 0..4 {
            for &i in live {
                let cells = blocks[i].w * blocks[i].h;
                let nb: Vec<usize> = neighbors[i].iter().copied().filter(|n| alive[*n]).collect();
                let ws: Vec<f64> = CLASSES
                    .iter()
                    .enumerate()
                    .map(|(ci, c)| {
                        weight_of(*c, cells)
                            * (p.homophily
                                * nb.iter().filter(|n| cls.get(n) == Some(&ci)).count() as f64)
                                .exp()
                    })
                    .collect();
                let k = g.pick_class(&ws);
                cls.insert(i, k);
            }
        }
    }
    let caps: Vec<usize> = CLASSES
        .iter()
        // A quota is never more than the rooms of the floor, so a quota of "as many as fit" follows the grid.
        .map(|c| (p.max_of.get(*c).max(0.0) as usize).min(live.len()))
        .collect();
    let mut counts = [0usize; 5];
    for &ci in cls.values() {
        counts[ci] += 1;
    }
    for ci in 0..CLASSES.len() {
        if counts[ci] <= caps[ci] {
            continue;
        }
        let excess: Vec<usize> = live.iter().copied().filter(|i| cls[i] == ci).collect();
        for &i in excess.iter().skip(caps[ci]) {
            if counts[ci] <= caps[ci] {
                break;
            }
            let cells = blocks[i].w * blocks[i].h;
            let mut ws: Vec<f64> = CLASSES
                .iter()
                .enumerate()
                .map(|(oi, c)| {
                    if oi != ci && counts[oi] < caps[oi] {
                        weight_of(*c, cells)
                    } else {
                        0.0
                    }
                })
                .collect();
            if ws.iter().sum::<f64>() <= 0.0 {
                // The block is too small for every class with room left (a star), so keep the cap anyway,
                // but only in classes the weights allow: a weight of 0 means never, however many rooms there are.
                for oi in 0..ws.len() {
                    if oi != ci && counts[oi] < caps[oi] && p.weights.get(CLASSES[oi]) > 0.0 {
                        ws[oi] = 1.0;
                    }
                }
            }
            let Some(new_class) = g.weighted(&ws) else {
                break;
            };
            cls.insert(i, new_class);
            counts[ci] -= 1;
            counts[new_class] += 1;
        }
    }
    if counts.iter().zip(&caps).any(|(count, cap)| count > cap) {
        g.log.push(
            "shape class caps cannot fit every room; at least one cap is exceeded".to_string(),
        );
    }
    cls
}

fn pinned_fit_seed(rect: Rect) -> u32 {
    let mut h = 0x811c_9dc5u32;
    for v in [rect.x0, rect.y0, rect.x1, rect.y1] {
        let bits = v.to_bits();
        h ^= (bits & 0xffff_ffff) as u32;
        h = h.wrapping_mul(0x0100_0193);
        h ^= (bits >> 32) as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

fn seed_pinned_rooms(g: &mut Gen<'_>, progress: &mut Option<&mut dyn FnMut(GenerationEvent)>) {
    let p = g.p;
    for pinned in &p.constraints.pinned_rooms {
        if !pinned.rect.is_valid() {
            continue;
        }
        let mut c = pinned.cls;
        let shape = if let Some(exact) = &pinned.shape {
            exact.clone()
        } else {
            let bx = Bx {
                x0: pinned.rect.x0,
                y0: pinned.rect.y0,
                x1: pinned.rect.x1,
                y1: pinned.rect.y1,
            };
            // Fit with a local seed derived from `pinned.rect` so pinned geometry stays
            // invariant across floor seeds and never shifts `g.rng` for other rooms.
            let mut local_rng = super::super::rng::Mulberry(pinned_fit_seed(pinned.rect));
            if let Some(s) = fit(c, bx, &mut local_rng, p, 4) {
                s
            } else {
                c = ShapeClass::Rect;
                let Some(s) = fit(ShapeClass::Rect, bx, &mut local_rng, p, 4) else {
                    continue;
                };
                s
            }
        };
        if (!p.constraints.forbidden_zones.is_empty()
            && p.constraints.shape_hits_forbidden(&shape, p.gap))
            || g.rooms
                .iter()
                .any(|o| shape_within(&o.shape, &shape, 2.0 * p.gap))
        {
            g.log
                .push("pinned room overlaps a forbidden zone or another pinned room".to_string());
            continue;
        }
        let id = g.rooms.len();
        let bounds = shape_bounds(&shape);
        g.rooms.push(Room {
            id,
            cls: c,
            bounds,
            center: centroid(&shape),
            area: area_of(&shape),
            rect: pinned.rect,
            ports: ports_of(id, &shape, p),
            shape,
            used: Vec::new(),
            leaf: false,
            alive: true,
            role: pinned.role.unwrap_or(Role::Plain),
            pinned: true,
        });
        report_progress(progress, || {
            GenerationEvent::RoomAdded(g.rooms[id].shape.clone())
        });
    }
}

/// Gives every live block a room. Returns the island of each room when the growth layout is on (empty otherwise).
#[expect(
    clippy::too_many_arguments,
    reason = "generation phase takes explicit context slices and callback"
)]
#[expect(
    clippy::expect_used,
    reason = "fallback rectangle always fits a valid block"
)]
pub(super) fn build_rooms(
    g: &mut Gen<'_>,
    blocks: &[Block],
    live: &[usize],
    alive: &[bool],
    neighbors: &[Vec<usize>],
    box_of: &dyn Fn(&Block) -> Bx,
    world: Bx,
    progress: &mut Option<&mut dyn FnMut(GenerationEvent)>,
) -> Vec<usize> {
    let p = g.p;
    let cls = assign_classes(g, blocks, live, alive, neighbors);
    seed_pinned_rooms(g, progress);

    /* Rooms: each block's shape, fitted (a rectangle when its class can't fit). */
    for &i in live.iter().filter(|_| p.layout != Layout::Growth) {
        let b = blocks[i];
        let bx = box_of(&b);
        let mut c = CLASSES[cls[&i]];
        let cells = b.w * b.h;
        let shape = if let Some(s) = fit(c, bx, &mut g.rng, p, cells) {
            s
        } else {
            g.log.push(format!(
                "block {}: {} does not fit, rect instead",
                i,
                c.name()
            ));
            c = ShapeClass::Rect;
            fit(ShapeClass::Rect, bx, &mut g.rng, p, cells).expect("a rect always fits a block")
        };
        if (!p.constraints.forbidden_zones.is_empty()
            && p.constraints.shape_hits_forbidden(&shape, p.gap))
            || g.rooms
                .iter()
                .any(|o| o.pinned && shape_within(&o.shape, &shape, 2.0 * p.gap))
        {
            continue;
        }
        let id = g.rooms.len();
        let bounds = shape_bounds(&shape);
        g.rooms.push(Room {
            id,
            cls: c,
            bounds,
            center: centroid(&shape),
            area: area_of(&shape),
            rect: Rect {
                x0: bx.x0,
                y0: bx.y0,
                x1: bx.x1,
                y1: bx.y1,
            },
            ports: ports_of(id, &shape, p),
            shape,
            used: Vec::new(),
            leaf: false,
            alive: true,
            role: Role::Plain,
            pinned: false,
        });
        report_progress(progress, || {
            GenerationEvent::RoomAdded(g.rooms[id].shape.clone())
        });
    }
    g.nodes = g.rooms.iter().map(|r| Node::Room { room: r.id }).collect();
    g.node_of_room = g.rooms.iter().map(|r| r.id).collect();

    if p.layout == Layout::Growth {
        let target = if p.growth.rooms > 0 {
            usize::try_from(p.growth.rooms).unwrap_or(1)
        } else {
            // Reserve half the requested leaf chamber budget so organic off-grid packing still
            // leaves pockets for leaf chambers while reaching ~90% of the grid's main rooms.
            let leaves = usize::try_from(p.leaves.max(0)).unwrap_or(0);
            live.len().saturating_sub(leaves / 2).max(1)
        };
        // The grown rooms are as large as the grid's blocks: their sizes (in cells) are the pool the growth draws from.
        let sizes: Vec<(i32, i32)> = live.iter().map(|&i| (blocks[i].w, blocks[i].h)).collect();
        grow_rooms(g, world, target, &sizes, progress)
    } else {
        Vec::new()
    }
}
