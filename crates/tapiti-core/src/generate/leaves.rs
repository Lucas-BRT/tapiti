//! §7.6 Leaf chambers: small rooms in the dropped cells, each hung by one corridor off a room nearby.

use super::{
    Bx, CLASSES, Candidate, Gen, GenerationEvent, Node, Rand, Rect, Role, Room, ShapeClass,
    SpatialHash, TopologyProfile, area_of, bounded, candidates_for_indexed, centroid, dist, fit,
    pflat_min, ports_of, region_within, report_progress, shape_bounds, shape_within,
};

fn build_leaf_room(g: &mut Gen<'_>, bx: Bx, leaf_weights: &[f64]) -> Option<Room> {
    let p = g.p;
    let mut c = CLASSES[g.pick_class(leaf_weights)];
    let mut shape = fit(c, bx, &mut g.rng, p, 1);
    if shape.is_none() {
        c = ShapeClass::Rect;
        shape = fit(ShapeClass::Rect, bx, &mut g.rng, p, 1);
    }
    let shape = shape?;
    let sb = bounded(shape.clone());
    if g.rooms
        .iter()
        .any(|o| o.alive && shape_within(&o.shape, &shape, 2.0 * p.gap))
        || g.edges
            .iter()
            .any(|e| region_within(std::slice::from_ref(&sb), &e.region, p.clear))
        || (!p.constraints.forbidden_zones.is_empty()
            && p.constraints.shape_hits_forbidden(&shape, p.gap))
    {
        return None;
    }
    let id = g.rooms.len();
    let bounds = shape_bounds(&shape);
    Some(Room {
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
        leaf: true,
        alive: true,
        role: Role::Plain,
        pinned: false,
    })
}

fn preferred_leaf_hosts(
    g: &Gen<'_>,
    create_branch: bool,
    extend_chain: Option<usize>,
    branch_tips: &[(usize, usize)],
    main_path_rooms: &[usize],
    center: [f64; 2],
) -> Vec<usize> {
    let p = g.p;
    let hosts: Vec<usize> = if create_branch {
        main_path_rooms.to_vec()
    } else if let Some(chain) = extend_chain {
        vec![branch_tips[chain].0]
    } else if p.topology.profile == TopologyProfile::Backbone {
        main_path_rooms.to_vec()
    } else {
        g.rooms
            .iter()
            .filter(|o| o.alive && !o.leaf)
            .map(|o| o.id)
            .collect()
    };
    let max_host_dist = if p.layout == super::Layout::Growth {
        2.3 * p.cell_w.max(p.cell_h)
    } else {
        1.8 * p.cell_w.max(p.cell_h)
    };
    hosts
        .into_iter()
        .filter(|host| {
            let room = &g.rooms[*host];
            room.alive && !g.locked_full(*host) && dist(room.center, center) <= max_host_dist
        })
        .collect()
}

fn commit_leaf_room(
    g: &mut Gen<'_>,
    id: usize,
    best: Candidate,
    room_index: &mut SpatialHash,
    progress: &mut Option<&mut dyn FnMut(GenerationEvent)>,
) {
    g.add_edge(
        g.node_of_room[best.a],
        g.node_of_room[best.b],
        best.pts,
        [Some(best.ports[0]), Some(best.ports[1])],
    );
    room_index.insert_bounds(id, g.rooms[id].bounds.lo, g.rooms[id].bounds.hi);
    let edge_id = g.edges.len() - 1;
    report_progress(progress, || GenerationEvent::EdgeUpdated {
        id: edge_id,
        pts: g.edges[edge_id].pts.clone(),
    });
    report_progress(progress, || {
        GenerationEvent::RoomAdded(g.rooms[id].shape.clone())
    });
}

/// Fills the spots (boxes of free space: the dropped grid cells, or the room beyond a free door of a grown layout) with leaf chambers,
/// then adds the side branches the topology profile asks for.
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "spot counts and non-negative leaf targets fit safely in usize and f64"
)]
pub(super) fn add_leaf_chambers(
    g: &mut Gen<'_>,
    spot_boxes: &[Bx],
    main_path: &[usize],
    main_path_rooms: &[usize],
    room_index: &mut SpatialHash,
    progress: &mut Option<&mut dyn FnMut(GenerationEvent)>,
) {
    let p = g.p;
    let topology_req = p.topology_requirements();
    let leaf_weights: Vec<f64> = CLASSES
        .iter()
        .map(|c| p.leaf_classes.get(*c).max(0.0))
        .collect();
    let mut spots: Vec<usize> = (0..spot_boxes.len()).collect();
    for i in (1..spots.len()).rev() {
        let j = (g.rng.next() * (i + 1) as f64).floor() as usize;
        spots.swap(i, j);
    }
    let (existing_branches, existing_branch_depth) =
        crate::topology::side_branch_stats(&g.nodes, &g.edges, main_path);
    let missing_branches = topology_req.min_branches.saturating_sub(existing_branches);
    let depth_goal = if existing_branch_depth < topology_req.min_branch_depth {
        topology_req.min_branch_depth
    } else {
        0
    };
    let target_leaves = usize::try_from(p.leaves.max(0)).unwrap_or(0);
    let mut branches_added = 0usize;
    let mut branch_tips: Vec<(usize, usize)> = Vec::new(); // (tip room, depth)
    let mut depth_branch: Option<usize> = None;
    let mut made_leaves = 0usize;
    for bi in spots {
        if g.stopped() {
            break;
        }
        let need_depth_branch = depth_goal > 0 && missing_branches == 0 && depth_branch.is_none();
        let depth_satisfied =
            depth_goal == 0 || depth_branch.is_some_and(|i| branch_tips[i].1 >= depth_goal);
        let profile_satisfied = branches_added >= missing_branches && depth_satisfied;
        if made_leaves >= target_leaves && profile_satisfied {
            break;
        }
        let Some(room) = build_leaf_room(g, spot_boxes[bi], &leaf_weights) else {
            continue;
        };
        let id = room.id;
        let center = room.center;
        g.rooms.push(room);
        g.nodes.push(Node::Room { room: id });
        g.node_of_room.push(g.nodes.len() - 1);
        let create_branch = branches_added < missing_branches || need_depth_branch;
        let extend_chain = (!create_branch)
            .then_some(depth_branch)
            .flatten()
            .filter(|&i| branch_tips[i].1 < depth_goal);
        let near_rooms = preferred_leaf_hosts(
            g,
            create_branch,
            extend_chain,
            &branch_tips,
            main_path_rooms,
            center,
        );
        let mut options: Vec<Candidate> = pflat_min(&near_rooms, 12, |o| {
            candidates_for_indexed(p, &g.rooms, id, *o, 2, room_index)
                .into_iter()
                .filter(|k| g.fits_now(k))
                .collect()
        });
        options.sort_by(|x, y| x.cost.total_cmp(&y.cost));
        let Some(best) = options.into_iter().next() else {
            g.rooms.pop();
            g.nodes.pop();
            g.node_of_room.pop();
            continue;
        };
        commit_leaf_room(g, id, best, room_index, progress);
        made_leaves += 1;
        if create_branch {
            branches_added += 1;
            branch_tips.push((id, 1));
            if depth_goal > 0 && depth_branch.is_none() {
                depth_branch = Some(branch_tips.len() - 1);
            }
        } else if let Some(chain) = extend_chain {
            branch_tips[chain] = (id, branch_tips[chain].1 + 1);
        }
    }
    let depth_satisfied =
        depth_goal == 0 || depth_branch.is_some_and(|i| branch_tips[i].1 >= depth_goal);
    if made_leaves < target_leaves {
        g.log
            .push(format!("{made_leaves} of {} leaf chambers fit", p.leaves));
    }
    if branches_added < missing_branches || !depth_satisfied {
        g.log.push(format!(
            "topology profile: added {branches_added} of {missing_branches} required side branches"
        ));
    }
}
