//! §7.4 `β_max`: the densest the floor could get, found by greedily filling cycles on a copy.

use super::{
    Action, AtomicBool, Gen, HashMap, Layout, Node, Ordering, Port, Proximity, SpatialHash, dist,
};
use std::cmp::Ordering as CmpOrdering;
use std::collections::BinaryHeap;

type BranchKey = (usize, usize, usize, usize);

#[derive(Clone, Copy)]
enum OptionRef {
    Static(usize),
    Branch(BranchKey),
}

#[derive(Clone, Copy)]
struct HeapEntry {
    weight: f64,
    kind_rank: u8,
    static_idx: usize,
    branch_key: BranchKey,
    target: OptionRef,
}

impl HeapEntry {
    const fn from_static(ci: usize, weight: f64) -> Self {
        Self {
            weight,
            kind_rank: 0,
            static_idx: ci,
            branch_key: (0, 0, 0, 0),
            target: OptionRef::Static(ci),
        }
    }

    const fn from_branch(key: BranchKey, weight: f64) -> Self {
        Self {
            weight,
            kind_rank: 1,
            static_idx: 0,
            branch_key: key,
            target: OptionRef::Branch(key),
        }
    }
}

impl PartialEq for HeapEntry {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == CmpOrdering::Equal
    }
}

impl Eq for HeapEntry {}

impl PartialOrd for HeapEntry {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(other))
    }
}

impl Ord for HeapEntry {
    fn cmp(&self, other: &Self) -> CmpOrdering {
        self.weight
            .total_cmp(&other.weight)
            .then_with(|| self.kind_rank.cmp(&other.kind_rank))
            .then_with(|| {
                if self.kind_rank == 0 {
                    self.static_idx.cmp(&other.static_idx)
                } else {
                    self.branch_key.cmp(&other.branch_key)
                }
            })
    }
}

fn pop_best_valid(g: &Gen<'_>, heap: &mut BinaryHeap<HeapEntry>) -> Option<Action> {
    while let Some(entry) = heap.pop() {
        match entry.target {
            OptionRef::Static(ci) => {
                if let Some(opt) = g.static_opts.get(ci).and_then(|o| *o)
                    && opt.weight.to_bits() == entry.weight.to_bits()
                {
                    return Some(opt.act);
                }
            }
            OptionRef::Branch(key) => {
                if let Some(opt) = g.branch_opts.get(&key)
                    && opt.weight.to_bits() == entry.weight.to_bits()
                {
                    return Some(opt.act);
                }
            }
        }
    }
    None
}

#[cfg(feature = "diagnostic-profile")]
use super::{Duration, Instant};

fn greedy_fill_beta(g: &mut Gen<'_>) -> i32 {
    #[cfg(feature = "diagnostic-profile")]
    let mut t_pop = Duration::ZERO;
    #[cfg(feature = "diagnostic-profile")]
    let mut t_apply = Duration::ZERO;
    #[cfg(feature = "diagnostic-profile")]
    let mut t_refresh = Duration::ZERO;
    #[cfg(feature = "diagnostic-profile")]
    let mut iters = 0usize;
    #[cfg(feature = "diagnostic-profile")]
    let mut pushes_static = 0usize;
    #[cfg(feature = "diagnostic-profile")]
    let mut pushes_branch = 0usize;

    let mut heap: BinaryHeap<HeapEntry> =
        BinaryHeap::with_capacity(g.static_opts.len() + g.branch_opts.len());
    for (ci, opt) in g.static_opts.iter().enumerate() {
        if let Some(o) = opt {
            heap.push(HeapEntry::from_static(ci, o.weight));
        }
    }
    for (&key, o) in &g.branch_opts {
        heap.push(HeapEntry::from_branch(key, o.weight));
    }
    let mut dirty_statics = Vec::new();
    let mut dirty_branches = Vec::new();
    loop {
        if g.stopped() {
            break;
        }
        #[cfg(feature = "diagnostic-profile")]
        let s_pop = Instant::now();
        let Some(best_act) = pop_best_valid(g, &mut heap) else {
            break;
        };
        #[cfg(feature = "diagnostic-profile")]
        {
            t_pop += s_pop.elapsed();
            iters += 1;
        }
        #[cfg(feature = "diagnostic-profile")]
        let s_apply = Instant::now();
        let changes = g.apply(best_act);
        #[cfg(feature = "diagnostic-profile")]
        {
            t_apply += s_apply.elapsed();
        }
        dirty_statics.clear();
        dirty_branches.clear();
        #[cfg(feature = "diagnostic-profile")]
        let s_refresh = Instant::now();
        g.refresh_option_cache_tracking(
            &changes,
            Some(&mut dirty_statics),
            Some(&mut dirty_branches),
        );
        #[cfg(feature = "diagnostic-profile")]
        {
            t_refresh += s_refresh.elapsed();
            pushes_static += dirty_statics.len();
            pushes_branch += dirty_branches.len();
        }
        for &ci in &dirty_statics {
            if let Some(o) = g.static_opts[ci] {
                heap.push(HeapEntry::from_static(ci, o.weight));
            }
        }
        for &key in &dirty_branches {
            if let Some(o) = g.branch_opts.get(&key) {
                heap.push(HeapEntry::from_branch(key, o.weight));
            }
        }
    }
    #[cfg(feature = "diagnostic-profile")]
    g.log.push(format!(
        "diag beta_fill: iters={iters} pop={:.2}ms apply={:.2}ms refresh={:.2}ms pushes_static={pushes_static} pushes_branch={pushes_branch} statics={} branches={}",
        t_pop.as_secs_f64() * 1_000.0,
        t_apply.as_secs_f64() * 1_000.0,
        t_refresh.as_secs_f64() * 1_000.0,
        g.statics.len(),
        g.branch_opts.len(),
    ));
    beta_now(g)
}

type IslandLinks = HashMap<(usize, usize), Vec<([usize; 2], f64)>>;

/// The nearest room pairs (at most six per pair of islands) that could bridge two islands.
fn cross_island_pairs(g: &Gen<'_>, island_of: &[usize], near_base: f64) -> Vec<[usize; 2]> {
    let cell = g.p.cell_w.max(g.p.cell_h).max(1.0);
    let max_bridge = near_base.max(7.0 * cell);
    let mut cross_by_islands: IslandLinks = HashMap::new();
    for a in 0..g.rooms.len() {
        if !g.rooms[a].alive {
            continue;
        }
        let Some(&ia) = island_of.get(a) else {
            continue;
        };
        for b in (a + 1)..g.rooms.len() {
            if !g.rooms[b].alive {
                continue;
            }
            let Some(&ib) = island_of.get(b) else {
                continue;
            };
            if ia == ib {
                continue;
            }
            let d = dist(g.rooms[a].center, g.rooms[b].center);
            if d <= max_bridge {
                let key = if ia < ib { (ia, ib) } else { (ib, ia) };
                cross_by_islands.entry(key).or_default().push(([a, b], d));
            }
        }
    }
    let mut keys: Vec<(usize, usize)> = cross_by_islands.keys().copied().collect();
    keys.sort_unstable();
    let mut out = Vec::new();
    for key in keys {
        if let Some(list) = cross_by_islands.get_mut(&key) {
            list.sort_by(|x, y| x.1.total_cmp(&y.1).then_with(|| x.0.cmp(&y.0)));
            out.extend(list.iter().take(6).map(|&(pair, _)| pair));
        }
    }
    out
}

/// Loads the cycle candidates into `g` and returns `(β_max, proximity pairs of the base graph)`.
/// The floor itself is left as it was: the fill is undone.
pub(super) fn measure_beta_max(
    g: &mut Gen<'_>,
    order: &[Proximity],
    near_base: f64,
    island_of: &[usize],
    room_index: &SpatialHash,
) -> (i32, Vec<[usize; 2]>) {
    let p = g.p;
    /* §7.4 β_max: greedily add the highest-weight valid cycle action on a copy.
     * This includes direct links, T branches and X crossings; an X contributes
     * two independent cycles, so counting only direct links understates the
     * density reference whenever junction actions are enabled.
     */
    // Cycle candidates come from the base proximity graph, not the radius the tree needed to reach a stray room.
    let mut all_pairs = g.proximity_pairs(order[0], near_base);
    if p.layout == Layout::Growth && p.growth.islands > 1 {
        let need_redundant_bridges = p.topology_requirements().min_exit_routes > 1;
        // Intra-island cycles always stay inside their clump. When redundant routes to the exit
        // are required across multiple islands, add the nearest cross-island pairs so secondary
        // bridges can close inter-island cycles without collapsing the archipelago layout.
        all_pairs.retain(|[a, b]| island_of.get(*a) == island_of.get(*b));
        if need_redundant_bridges {
            all_pairs.extend(cross_island_pairs(g, island_of, near_base));
            all_pairs.sort_unstable();
            all_pairs.dedup();
        }
    }
    let live_pairs: Vec<[usize; 2]> = all_pairs
        .iter()
        .copied()
        .filter(|[a, b]| {
            g.rooms[*a].alive && g.rooms[*b].alive && !g.rooms[*a].leaf && !g.rooms[*b].leaf
        })
        .collect();
    #[cfg(feature = "diagnostic-profile")]
    let s_ensure = Instant::now();
    g.ensure(&live_pairs, room_index);
    #[cfg(feature = "diagnostic-profile")]
    let t_ensure = s_ensure.elapsed();
    g.statics.clear();
    for [a, b] in &live_pairs {
        if let Some(mut candidates) = g.cache.remove(&(*a, *b)) {
            g.statics.append(&mut candidates);
        }
    }
    // Candidate vectors from the earlier, relaxed tree graph are no longer
    // needed; keeping them would duplicate all corridor geometry during the
    // expensive cycle phase.
    g.cache = HashMap::new();
    g.no_fit = g.statics.iter().map(|_| AtomicBool::new(false)).collect();
    g.no_cross = g.statics.iter().map(|_| AtomicBool::new(false)).collect();
    #[cfg(feature = "diagnostic-profile")]
    let s_init = Instant::now();
    g.rebuild_option_cache();
    #[cfg(feature = "diagnostic-profile")]
    let t_init = s_init.elapsed();
    let beta_max;
    {
        let save_used: Vec<Vec<Port>> = g.rooms.iter().map(|r| r.used.clone()).collect();
        let save_nodes = g.nodes.clone();
        let save_edges = g.edges.clone();
        let save_static_opts = g.static_opts.clone();
        let save_branch_opts = g.branch_opts.clone();
        beta_max = greedy_fill_beta(g);
        g.nodes = save_nodes;
        g.edges = save_edges;
        let cell = [g.p.cell_w, g.p.cell_h]
            .into_iter()
            .filter(|v| v.is_finite())
            .map(f64::abs)
            .fold(1.0, f64::max);
        g.edge_index = SpatialHash::new(cell);
        for e in &g.edges {
            g.edge_index.insert_region(e.id, &e.region);
        }
        for (r, u) in g.rooms.iter_mut().zip(save_used) {
            r.used = u;
        }
        // The copy may have marked candidates as permanently blocked only
        // because of additions made during this hypothetical maximal fill.
        for blocked in &g.no_fit {
            blocked.store(false, Ordering::Relaxed);
        }
        for blocked in &g.no_cross {
            blocked.store(false, Ordering::Relaxed);
        }
        #[cfg(feature = "diagnostic-profile")]
        let s_end = Instant::now();
        g.static_opts = save_static_opts;
        g.branch_opts = save_branch_opts;
        #[cfg(feature = "diagnostic-profile")]
        g.log.push(format!(
            "diag beta_setup: ensure={:.2}ms rebuild_init={:.2}ms restore_end={:.2}ms pairs={}",
            t_ensure.as_secs_f64() * 1_000.0,
            t_init.as_secs_f64() * 1_000.0,
            s_end.elapsed().as_secs_f64() * 1_000.0,
            live_pairs.len(),
        ));
    }
    (beta_max, all_pairs)
}

/// Independent cycles of the floor: edges minus vertices (alive rooms and junctions) plus one.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "room, junction, and edge counts fit comfortably in i32"
)]
pub(super) fn beta_now(g: &Gen<'_>) -> i32 {
    let alive_rooms = g.rooms.iter().filter(|r| r.alive).count() as i32;
    g.edges.len() as i32
        - (alive_rooms
            + g.nodes
                .iter()
                .filter(|n| matches!(n, Node::Junction { .. }))
                .count() as i32)
        + 1
}
