//! The graph measures of a stage (§6.2), over the refined graph H (rooms and junctions as nodes, corridor branches as edges).

use crate::generate::{Edge, Floor, Node, Room};
use crate::geom::polyline_length;
use crate::spectral::RoomGraph;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, VecDeque};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Metrics {
    pub rooms: usize,
    pub leaf_chambers: usize,
    pub junctions: usize,
    pub edges: usize,
    pub beta: i32,
    pub beta_max: i32,
    pub beta_target: i32,
    pub delta: f64,
    pub mean_degree: f64,
    pub leaves: usize,
    pub bridges: usize,
    pub bridge_share: f64,
    pub articulations: usize,
    pub hops_to_exit: Option<f64>,
    pub diameter: f64,
    pub routes_to_exit: Option<usize>,
    pub cycle_girth: Option<usize>,
    pub side_branches: usize,
    pub deepest_branch: usize,
    pub max_node_degree: usize,
    pub geometric_path_to_exit: Option<f64>,
    pub lambda2: f64,
    pub by_class: BTreeMap<String, usize>,
}

struct Tarjan<'a> {
    adj: &'a [Vec<(usize, usize)>],
    disc: Vec<i32>,
    low: Vec<i32>,
    time: i32,
    bridges: usize,
    cut: Vec<bool>,
}

impl Tarjan<'_> {
    fn dfs(&mut self, u: usize, via: Option<usize>) {
        self.disc[u] = self.time;
        self.low[u] = self.time;
        self.time += 1;
        let mut children = 0;
        for &(to, id) in &self.adj[u] {
            if Some(id) == via {
                continue;
            }
            if self.disc[to] < 0 {
                children += 1;
                self.dfs(to, Some(id));
                self.low[u] = self.low[u].min(self.low[to]);
                if self.low[to] > self.disc[u] {
                    self.bridges += 1;
                }
                if via.is_some() && self.low[to] >= self.disc[u] {
                    self.cut[u] = true;
                }
            } else {
                self.low[u] = self.low[u].min(self.disc[to]);
            }
        }
        if via.is_none() && children > 1 {
            self.cut[u] = true;
        }
    }
}

pub(crate) fn room_hops_in_adj(
    nodes: &[Node],
    adj: &[Vec<(usize, usize)>],
    from: usize,
) -> Vec<f64> {
    let mut out = vec![f64::INFINITY; nodes.len()];
    out[from] = 0.0;
    let mut dq: VecDeque<usize> = VecDeque::from([from]);
    while let Some(u) = dq.pop_front() {
        for &(v, _) in &adj[u] {
            let is_room = matches!(nodes[v], Node::Room { .. });
            let w = out[u] + if is_room { 1.0 } else { 0.0 };
            if w < out[v] {
                out[v] = w;
                if is_room {
                    dq.push_back(v);
                } else {
                    dq.push_front(v);
                }
            }
        }
    }
    out
}

/// The longest shortest walk between two rooms, in room hops.
fn room_diameter(
    nodes: &[Node],
    adj: &[Vec<(usize, usize)>],
    rooms: &[&Room],
    room_node: &[usize],
) -> f64 {
    crate::par::pmap(rooms, |r| {
        room_hops_in_adj(nodes, adj, room_node[r.id])
            .into_iter()
            .zip(nodes)
            .filter(|(hops, node)| matches!(node, Node::Room { .. }) && hops.is_finite())
            .map(|(hops, _)| hops)
            .fold(0.0, f64::max)
    })
    .into_iter()
    .fold(0.0, f64::max)
}

/// Edge-disjoint routes entrance → exit (Menger): unit-capacity max flow on H.
fn edge_disjoint_routes(
    edges: &[Edge],
    adj: &[Vec<(usize, usize)>],
    start_node: usize,
    exit_target: usize,
) -> usize {
    let mut cap: HashMap<(usize, usize), i32> = HashMap::new();
    for ed in edges {
        *cap.entry((ed.u, ed.v)).or_insert(0) += 1;
        *cap.entry((ed.v, ed.u)).or_insert(0) += 1;
    }
    let mut routes = 0;
    loop {
        let mut prev: HashMap<usize, Option<usize>> = HashMap::from([(start_node, None)]);
        let mut q: VecDeque<usize> = VecDeque::from([start_node]);
        while let Some(u) = q.pop_front() {
            if prev.contains_key(&exit_target) {
                break;
            }
            for &(v, _) in &adj[u] {
                if !prev.contains_key(&v) && *cap.get(&(u, v)).unwrap_or(&0) > 0 {
                    prev.insert(v, Some(u));
                    q.push_back(v);
                }
            }
        }
        if !prev.contains_key(&exit_target) {
            break;
        }
        let mut v = exit_target;
        while v != start_node {
            let Some(u) = prev.get(&v).copied().flatten() else {
                break;
            };
            if let Some(entry) = cap.get_mut(&(u, v)) {
                *entry -= 1;
            }
            *cap.entry((v, u)).or_insert(0) += 1;
            v = u;
        }
        routes += 1;
    }
    routes
}

pub(crate) fn floor_graph(d: &Floor) -> (Vec<Vec<(usize, usize)>>, Vec<usize>) {
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); d.nodes.len()];
    for ed in &d.edges {
        adj[ed.u].push((ed.v, ed.id));
        adj[ed.v].push((ed.u, ed.id));
    }
    let mut room_node = vec![usize::MAX; d.rooms.len()];
    for (i, node) in d.nodes.iter().enumerate() {
        if let Node::Room { room } = node {
            room_node[*room] = i;
        }
    }
    (adj, room_node)
}

#[must_use]
#[expect(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    reason = "graph vertex, edge, and degree counts fit comfortably within i32 and exact f64 range"
)]
pub fn metrics_of(d: &Floor) -> Metrics {
    let live_count = d
        .nodes
        .iter()
        .filter(|node| match node {
            Node::Junction { .. } => true,
            Node::Room { room } => d.rooms[*room].alive,
        })
        .count();
    let (v_count, e_count) = (live_count as i32, d.edges.len() as i32);
    let rooms: Vec<&Room> = d.rooms.iter().filter(|r| r.alive).collect();
    let beta = e_count - v_count + 1;

    let (adj, room_node) = floor_graph(d);
    // The entrance when there is one; otherwise any live room, only to root the walks below.
    let start_node = room_node[d.origin()];
    let exit_node = d
        .entrance
        .zip(d.exit)
        .filter(|(entrance, exit)| entrance != exit)
        .map(|(_, exit)| room_node[exit]);
    let (side_branches, deepest_branch) =
        crate::topology::side_branch_stats(&d.nodes, &d.edges, &d.main_path);
    let geometric_path_to_exit = exit_node.map(|exit_node| {
        crate::topology::shortest_path(d.nodes.len(), &d.edges, start_node, exit_node).map_or(
            0.0,
            |(_, path)| {
                path.into_iter()
                    .map(|i| polyline_length(&d.edges[i].pts))
                    .sum()
            },
        )
    });
    let mut tarjan = Tarjan {
        adj: &adj,
        disc: vec![-1; d.nodes.len()],
        low: vec![0; d.nodes.len()],
        time: 0,
        bridges: 0,
        cut: vec![false; d.nodes.len()],
    };
    tarjan.dfs(start_node, None);

    let from_start = room_hops_in_adj(&d.nodes, &adj, start_node);
    let diameter = room_diameter(&d.nodes, &adj, &rooms, &room_node);
    let routes_to_exit =
        exit_node.map(|exit_target| edge_disjoint_routes(&d.edges, &adj, start_node, exit_target));

    let by_class = rooms.iter().fold(BTreeMap::new(), |mut map, r| {
        *map.entry(r.cls.name().to_string()).or_insert(0) += 1;
        map
    });
    let hops = exit_node.map_or(f64::INFINITY, |exit| from_start[exit]);
    Metrics {
        rooms: rooms.iter().filter(|r| !r.leaf).count(),
        leaf_chambers: rooms.iter().filter(|r| r.leaf).count(),
        junctions: d
            .nodes
            .iter()
            .filter(|n| matches!(n, Node::Junction { .. }))
            .count(),
        edges: d.edges.len(),
        beta,
        beta_max: d.beta_max,
        beta_target: d.beta_target,
        delta: if d.beta_max > 0 {
            f64::from(beta) / f64::from(d.beta_max)
        } else {
            0.0
        },
        mean_degree: rooms.iter().map(|r| r.used.len() as f64).sum::<f64>()
            / rooms.len().max(1) as f64,
        leaves: rooms.iter().filter(|r| r.used.len() == 1).count(),
        bridges: tarjan.bridges,
        bridge_share: if e_count > 0 {
            tarjan.bridges as f64 / f64::from(e_count)
        } else {
            0.0
        },
        articulations: (0..d.nodes.len())
            .filter(|i| tarjan.cut[*i] && matches!(d.nodes[*i], Node::Room { .. }))
            .count(),
        hops_to_exit: hops.is_finite().then_some(hops),
        diameter,
        routes_to_exit,
        cycle_girth: if beta > 0 {
            crate::topology::cycle_girth(d.nodes.len(), &d.edges)
        } else {
            None
        },
        side_branches,
        deepest_branch,
        max_node_degree: crate::topology::max_degree(d.nodes.len(), &d.edges),
        geometric_path_to_exit,
        lambda2: RoomGraph::of_floor(d, &adj, &rooms, &room_node).lambda2(),
        by_class,
    }
}
