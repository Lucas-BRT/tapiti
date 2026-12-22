//! The graph measures of a stage (§6.2), over the refined graph H (rooms and junctions as nodes, corridor branches as edges).

use crate::generate::{Edge, Floor, Node, Room};
use crate::geom::polyline_length;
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

fn room_hops_in_adj(nodes: &[Node], adj: &[Vec<(usize, usize)>], from: usize) -> Vec<f64> {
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

fn room_laplacian(
    d: &Floor,
    adj: &[Vec<(usize, usize)>],
    rooms: &[&Room],
    room_node: &[usize],
) -> (Vec<f64>, f64) {
    let nodes = &d.nodes;
    let junction = d.params.junction;
    let mut diameter = 0.0f64;
    let n = rooms.len();
    // One contiguous allocation avoids one `Vec` header/allocation per row and
    // improves locality in the dense Jacobi eigensolver.
    let mut lap = vec![0.0f64; n * n];
    for (ri, r) in rooms.iter().enumerate() {
        let h = room_hops_in_adj(nodes, adj, room_node[r.id]);
        for (i, distance) in h.iter().enumerate() {
            if matches!(nodes[i], Node::Room { .. }) && distance.is_finite() {
                diameter = diameter.max(*distance);
            }
        }
        if junction.is_none() {
            for (oj, o) in rooms.iter().enumerate().skip(ri + 1) {
                #[expect(
                    clippy::float_cmp,
                    reason = "BFS hop counts are exact integer values stored as f64"
                )]
                if h[room_node[o.id]] == 1.0 {
                    lap[ri * n + oj] -= 1.0;
                    lap[oj * n + ri] -= 1.0;
                    lap[ri * n + ri] += 1.0;
                    lap[oj * n + oj] += 1.0;
                }
            }
        }
    }
    if let Some(omega) = junction {
        lap = weighted_room_laplacian(nodes, &d.edges, adj, rooms, omega);
    }
    (lap, diameter)
}

/// Effective room Laplacian under finite junction conductance `ω_h` via Kron/Schur reduction.
///
/// Each edge incident to a junction of degree `k` carries conductance `k · ω / (1 + ω)`, so
/// eliminating a single degree-`k` junction yields pairwise effective conductance `ω / (1 + ω)`
/// between its rooms and converges smoothly to the unweighted room Laplacian as `ω -> ∞`.
#[expect(
    clippy::cast_precision_loss,
    reason = "junction degrees are small counts"
)]
fn weighted_room_laplacian(
    nodes: &[Node],
    edges: &[Edge],
    adj: &[Vec<(usize, usize)>],
    rooms: &[&Room],
    omega: f64,
) -> Vec<f64> {
    let n = rooms.len();
    let mut room_index = vec![usize::MAX; nodes.len()];
    for (ri, r) in rooms.iter().enumerate() {
        for (ni, node) in nodes.iter().enumerate() {
            if matches!(node, Node::Room { room } if *room == r.id) {
                room_index[ni] = ri;
                break;
            }
        }
    }
    let mut junc_index = vec![usize::MAX; nodes.len()];
    let mut m = 0usize;
    for (ni, node) in nodes.iter().enumerate() {
        if matches!(node, Node::Junction { .. }) {
            junc_index[ni] = m;
            m += 1;
        }
    }
    let factor = if !omega.is_finite() || omega <= 0.0 {
        0.0
    } else {
        omega / (1.0 + omega)
    };
    let mut room_block = vec![0.0f64; n * n];
    let mut cross_block = vec![0.0f64; n * m];
    let mut junc_block = vec![0.0f64; m * m];
    for e in edges {
        let (ru, rv) = (room_index[e.u], room_index[e.v]);
        let (ju, jv) = (junc_index[e.u], junc_index[e.v]);
        if ru != usize::MAX && rv != usize::MAX {
            room_block[ru * n + rv] -= 1.0;
            room_block[rv * n + ru] -= 1.0;
            room_block[ru * n + ru] += 1.0;
            room_block[rv * n + rv] += 1.0;
        } else if factor > 0.0 {
            if ru != usize::MAX && jv != usize::MAX {
                let w = adj[e.v].len().max(1) as f64 * factor;
                room_block[ru * n + ru] += w;
                junc_block[jv * m + jv] += w;
                cross_block[ru * m + jv] -= w;
            } else if rv != usize::MAX && ju != usize::MAX {
                let w = adj[e.u].len().max(1) as f64 * factor;
                room_block[rv * n + rv] += w;
                junc_block[ju * m + ju] += w;
                cross_block[rv * m + ju] -= w;
            } else if ju != usize::MAX && jv != usize::MAX {
                let deg = adj[e.u].len().max(adj[e.v].len()).max(1) as f64;
                let w = deg * factor;
                junc_block[ju * m + ju] += w;
                junc_block[jv * m + jv] += w;
                junc_block[ju * m + jv] -= w;
                junc_block[jv * m + ju] -= w;
            }
        }
    }
    if m == 0 || factor <= 0.0 {
        return room_block;
    }
    kron_reduce(&mut room_block, &cross_block, &junc_block, n, m);
    room_block
}

/// Applies the Schur complement `room_block -= cross_block * junc_block^-1 * cross_block^T`.
fn kron_reduce(
    room_block: &mut [f64],
    cross_block: &[f64],
    junc_block: &[f64],
    n: usize,
    m: usize,
) {
    let stride = m + n;
    let mut aug = vec![0.0f64; m * stride];
    for r in 0..m {
        for c in 0..m {
            aug[r * stride + c] = junc_block[r * m + c];
        }
        for c in 0..n {
            aug[r * stride + m + c] = cross_block[c * m + r];
        }
    }
    for col in 0..m {
        let mut pivot = col;
        let mut best = aug[col * stride + col].abs();
        for row in (col + 1)..m {
            let v = aug[row * stride + col].abs();
            if v > best {
                best = v;
                pivot = row;
            }
        }
        if best < 1e-15 {
            continue;
        }
        if pivot != col {
            for k in col..stride {
                aug.swap(col * stride + k, pivot * stride + k);
            }
        }
        let diag = aug[col * stride + col];
        for k in col..stride {
            aug[col * stride + k] /= diag;
        }
        for row in 0..m {
            if row == col {
                continue;
            }
            let scale = aug[row * stride + col];
            if scale.abs() < 1e-15 {
                continue;
            }
            for k in col..stride {
                aug[row * stride + k] -= scale * aug[col * stride + k];
            }
        }
    }
    for i in 0..n {
        for j in 0..n {
            let mut sum = 0.0;
            for k in 0..m {
                sum += cross_block[i * m + k] * aug[k * stride + m + j];
            }
            room_block[i * n + j] -= sum;
        }
    }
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

fn floor_graph(d: &Floor) -> (Vec<Vec<(usize, usize)>>, Vec<usize>) {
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
    let (lap, diameter) = room_laplacian(d, &adj, &rooms, &room_node);
    let routes_to_exit =
        exit_node.map(|exit_target| edge_disjoint_routes(&d.edges, &adj, start_node, exit_target));

    // λ₂ of the room graph's Laplacian (rooms joined through any corridor), by Jacobi rotations.
    let mut eig = jacobi(lap, rooms.len());
    eig.sort_by(f64::total_cmp);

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
        lambda2: if eig.len() > 1 { eig[1] } else { 0.0 },
        by_class,
    }
}

/// The eigenvalues of a small symmetric matrix (cyclic Jacobi).
#[expect(
    clippy::many_single_char_names,
    reason = "standard cyclic Jacobi rotation variables (a, n, p, q, t, c, s, k)"
)]
fn jacobi(mut a: Vec<f64>, n: usize) -> Vec<f64> {
    for _ in 0..60 {
        let mut off = 0.0;
        for i in 0..n {
            for j in (i + 1)..n {
                let value = a[i * n + j];
                off += value * value;
            }
        }
        if off < 1e-18 {
            break;
        }
        for p in 0..n {
            for q in (p + 1)..n {
                let apq = a[p * n + q];
                if apq.abs() < 1e-15 {
                    continue;
                }
                let theta = (a[q * n + q] - a[p * n + p]) / (2.0 * apq);
                let sign = if theta >= 0.0 { 1.0 } else { -1.0 };
                let t = sign / (theta.abs() + (theta * theta + 1.0).sqrt());
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..n {
                    let (akp, akq) = (a[k * n + p], a[k * n + q]);
                    a[k * n + p] = c * akp - s * akq;
                    a[k * n + q] = s * akp + c * akq;
                }
                for k in 0..n {
                    let (apk, aqk) = (a[p * n + k], a[q * n + k]);
                    a[p * n + k] = c * apk - s * aqk;
                    a[q * n + k] = s * apk + c * aqk;
                }
            }
        }
    }
    (0..n).map(|i| a[i * n + i]).collect()
}
