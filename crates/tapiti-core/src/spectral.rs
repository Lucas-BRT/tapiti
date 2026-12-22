//! λ₂, the second smallest eigenvalue of the room graph's Laplacian (§6.2), without forming the dense matrix.
//!
//! Lanczos runs on the inverse of the Laplacian (off the constant vector), where λ₂ is the largest eigenvalue and shows up in about ten
//! steps. Each step solves one sparse system by conjugate gradients. Junctions stay in that system as extra vertices with nothing injected
//! in them, which gives the same answer on the rooms as eliminating them (Kron reduction).

use crate::generate::{Floor, Node, Room};

/// Relative residual at which a linear solve stops.
const SOLVE_TOLERANCE: f64 = 1e-11;
/// Conjugate gradients end in at most one step per vertex in exact arithmetic; rounding can ask for a few times more.
const SOLVE_STEPS_PER_VERTEX: usize = 20;
/// Relative change of the eigenvalue, twice in a row, at which Lanczos stops.
const EIGENVALUE_TOLERANCE: f64 = 1e-12;
/// A next vector this small, relative to the eigenvalue, is the error of the linear solves and not a new direction.
const BREAKDOWN_TOLERANCE: f64 = 100.0 * SOLVE_TOLERANCE;
const STABLE_STEPS: usize = 2;
const MAX_LANCZOS_STEPS: usize = 60;
/// Knuth's multiplicative hash: a fixed start with no symmetry of its own, so it is not orthogonal to the vector we look for.
const START_HASH: u32 = 2_654_435_761;

/// Vertices `0..rooms` are the live rooms; the junctions that carry a finite conductance come after them.
pub(crate) struct RoomGraph {
    rooms: usize,
    links: Vec<Vec<(usize, f64)>>,
    /// Sum of the conductances at each vertex: the diagonal of the Laplacian.
    degree: Vec<f64>,
}

impl RoomGraph {
    fn new(rooms: usize, links: Vec<Vec<(usize, f64)>>) -> Self {
        let degree = links
            .iter()
            .map(|l| l.iter().map(|(_, w)| w).sum())
            .collect();
        Self {
            rooms,
            links,
            degree,
        }
    }

    pub(crate) fn of_floor(
        d: &Floor,
        adj: &[Vec<(usize, usize)>],
        rooms: &[&Room],
        room_node: &[usize],
    ) -> Self {
        let mut vertex = vec![None; d.nodes.len()];
        for (i, r) in rooms.iter().enumerate() {
            vertex[room_node[r.id]] = Some(i);
        }
        let links = match d.params.junction {
            None => merged_links(&d.nodes, adj, rooms, room_node, &vertex),
            Some(omega) => conductance_links(d, adj, rooms.len(), vertex, omega),
        };
        Self::new(rooms.len(), links)
    }

    /// The second smallest eigenvalue; 0 when some room cannot be reached, or with fewer than two rooms.
    pub(crate) fn lambda2(&self) -> f64 {
        if self.rooms < 2 || !self.connects_all_rooms() {
            return 0.0;
        }
        let mut start: Vec<f64> = (0u32..)
            .take(self.rooms)
            .map(|i| f64::from(i.wrapping_mul(START_HASH) >> 16) / 65536.0)
            .collect();
        center(&mut start);
        let norm = dot(&start, &start).sqrt();
        scale(&mut start, 1.0 / norm);

        let mut basis = vec![start];
        let (mut diagonal, mut off_diagonal) = (Vec::new(), Vec::new());
        let (mut top, mut stable) = (0.0f64, 0);
        for step in 0..MAX_LANCZOS_STEPS.min(self.rooms - 1) {
            let mut w = self.solve(&basis[step]);
            diagonal.push(dot(&w, &basis[step]));
            // Full reorthogonalization, twice: without it rounding brings back copies of the vectors already found.
            for _ in 0..2 {
                for b in &basis {
                    let c = dot(&w, b);
                    add_scaled(&mut w, -c, b);
                }
            }
            let next = largest_eigenvalue(&diagonal, &off_diagonal);
            stable = if (next - top).abs() <= EIGENVALUE_TOLERANCE * next {
                stable + 1
            } else {
                0
            };
            top = next;
            let norm = dot(&w, &w).sqrt();
            // A vanishing remainder means the vectors found so far already hold the answer.
            if stable >= STABLE_STEPS || norm <= BREAKDOWN_TOLERANCE * top {
                break;
            }
            off_diagonal.push(norm);
            scale(&mut w, 1.0 / norm);
            // Scaling a small vector up also scales the rounding that left it off centre.
            center(&mut w);
            basis.push(w);
        }
        if top > 0.0 { 1.0 / top } else { 0.0 }
    }

    fn connects_all_rooms(&self) -> bool {
        let mut seen = vec![false; self.links.len()];
        seen[0] = true;
        let mut todo = vec![0];
        while let Some(u) = todo.pop() {
            for &(v, _) in &self.links[u] {
                if !seen[v] {
                    seen[v] = true;
                    todo.push(v);
                }
            }
        }
        seen[..self.rooms].iter().all(|s| *s)
    }

    /// Laplacian times `x`.
    fn apply(&self, x: &[f64]) -> Vec<f64> {
        self.links
            .iter()
            .zip(&self.degree)
            .zip(x)
            .map(|((links, degree), xi)| {
                degree * xi - links.iter().map(|&(j, w)| w * x[j]).sum::<f64>()
            })
            .collect()
    }

    /// The centred potentials of the rooms when `injected` (which sums to 0) flows into them: conjugate gradients with the diagonal as
    /// preconditioner. Should it run out of steps, the best answer so far is returned.
    fn solve(&self, injected: &[f64]) -> Vec<f64> {
        let total = self.links.len();
        let precondition = |r: &[f64]| -> Vec<f64> {
            r.iter()
                .zip(&self.degree)
                .map(|(r, d)| if *d > 0.0 { r / d } else { 0.0 })
                .collect()
        };
        let mut residual = injected.to_vec();
        residual.resize(total, 0.0);
        let goal = SOLVE_TOLERANCE * dot(&residual, &residual).sqrt();
        let mut x = vec![0.0; total];
        let mut z = precondition(&residual);
        let mut direction = z.clone();
        let mut rz = dot(&residual, &z);
        for _ in 0..SOLVE_STEPS_PER_VERTEX * total {
            let image = self.apply(&direction);
            let curvature = dot(&direction, &image);
            if curvature <= 0.0 {
                break;
            }
            let step = rz / curvature;
            add_scaled(&mut x, step, &direction);
            add_scaled(&mut residual, -step, &image);
            if dot(&residual, &residual).sqrt() <= goal {
                break;
            }
            z = precondition(&residual);
            let next = dot(&residual, &z);
            let ratio = next / rz;
            rz = next;
            for (d, z) in direction.iter_mut().zip(&z) {
                *d = z + ratio * *d;
            }
        }
        x.truncate(self.rooms);
        center(&mut x);
        x
    }
}

/// Infinite conductance: rooms joined through any run of junctions count as joined once, directly.
fn merged_links(
    nodes: &[Node],
    adj: &[Vec<(usize, usize)>],
    rooms: &[&Room],
    room_node: &[usize],
    vertex: &[Option<usize>],
) -> Vec<Vec<(usize, f64)>> {
    // The room whose walk last saw each node, so the marks need no clearing.
    let mut seen_by = vec![usize::MAX; nodes.len()];
    rooms
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let mut links = Vec::new();
            seen_by[room_node[r.id]] = i;
            let mut todo = vec![room_node[r.id]];
            while let Some(u) = todo.pop() {
                for &(v, _) in &adj[u] {
                    if seen_by[v] == i {
                        continue;
                    }
                    seen_by[v] = i;
                    if matches!(nodes[v], Node::Junction { .. }) {
                        todo.push(v);
                    } else if let Some(j) = vertex[v] {
                        links.push((j, 1.0));
                    }
                }
            }
            links
        })
        .collect()
}

/// Finite junction conductance `ω_h`: an edge at a junction of degree `k` carries `k · ω / (1 + ω)`, so eliminating a lone junction leaves
/// `ω / (1 + ω)` between its rooms, which tends to the merged graph as `ω → ∞`. With no conductance those edges carry nothing.
#[expect(
    clippy::cast_precision_loss,
    reason = "junction degrees are small counts"
)]
fn conductance_links(
    d: &Floor,
    adj: &[Vec<(usize, usize)>],
    rooms: usize,
    mut vertex: Vec<Option<usize>>,
    omega: f64,
) -> Vec<Vec<(usize, f64)>> {
    let factor = if omega.is_finite() && omega > 0.0 {
        omega / (1.0 + omega)
    } else {
        0.0
    };
    let mut links = vec![Vec::new(); rooms];
    if factor > 0.0 {
        for (node, vertex) in d.nodes.iter().zip(&mut vertex) {
            if matches!(node, Node::Junction { .. }) {
                *vertex = Some(links.len());
                links.push(Vec::new());
            }
        }
    }
    for e in &d.edges {
        let (Some(u), Some(v)) = (vertex[e.u], vertex[e.v]) else {
            continue;
        };
        let junction_degree = [e.u, e.v]
            .into_iter()
            .filter(|n| matches!(d.nodes[*n], Node::Junction { .. }))
            .map(|n| adj[n].len())
            .max();
        let w = junction_degree.map_or(1.0, |k| k as f64 * factor);
        links[u].push((v, w));
        links[v].push((u, w));
    }
    links
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

fn scale(x: &mut [f64], by: f64) {
    for v in x {
        *v *= by;
    }
}

fn add_scaled(x: &mut [f64], by: f64, y: &[f64]) {
    for (x, y) in x.iter_mut().zip(y) {
        *x += by * y;
    }
}

/// Removes the constant part, which the Laplacian sends to 0.
#[expect(clippy::cast_precision_loss, reason = "room counts are far below 2^52")]
fn center(x: &mut [f64]) {
    let mean = x.iter().sum::<f64>() / x.len() as f64;
    for v in x {
        *v -= mean;
    }
}

/// Of the symmetric tridiagonal matrix with this diagonal and (at least) these entries beside it.
fn largest_eigenvalue(diagonal: &[f64], off_diagonal: &[f64]) -> f64 {
    let n = diagonal.len();
    let mut a = vec![0.0; n * n];
    for (i, v) in diagonal.iter().enumerate() {
        a[i * n + i] = *v;
    }
    for (i, v) in off_diagonal.iter().enumerate().take(n.saturating_sub(1)) {
        a[i * n + i + 1] = *v;
        a[(i + 1) * n + i] = *v;
    }
    jacobi(a, n).into_iter().fold(0.0, f64::max)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::generate::{Edge, generate};
    use crate::params::{Params, Proximity, Size, params_of_size, rich_of_size};
    use std::f64::consts::PI;

    const TOLERANCE: f64 = 1e-9;

    fn assert_close(sparse: f64, expected: f64, what: &str) {
        assert!(
            (sparse - expected).abs() <= TOLERANCE * expected.abs().max(1e-6),
            "{what}: λ₂ = {sparse}, expected {expected}"
        );
    }

    fn grid(cols: usize, rows: usize) -> RoomGraph {
        let mut links = vec![Vec::new(); cols * rows];
        let mut join = |a: usize, b: usize| {
            links[a].push((b, 1.0));
            links[b].push((a, 1.0));
        };
        for y in 0..rows {
            for x in 0..cols {
                if x + 1 < cols {
                    join(y * cols + x, y * cols + x + 1);
                }
                if y + 1 < rows {
                    join(y * cols + x, (y + 1) * cols + x);
                }
            }
        }
        RoomGraph::new(cols * rows, links)
    }

    /// The dense way: every eigenvalue of the full room matrix.
    fn dense_lambda2(d: &Floor) -> f64 {
        let (adj, room_node) = crate::metrics::floor_graph(d);
        let rooms: Vec<&Room> = d.rooms.iter().filter(|r| r.alive).collect();
        let n = rooms.len();
        let laplacian = d.params.junction.map_or_else(
            || {
                let mut lap = vec![0.0; n * n];
                for (i, r) in rooms.iter().enumerate() {
                    let hops = crate::metrics::room_hops_in_adj(&d.nodes, &adj, room_node[r.id]);
                    for (j, o) in rooms.iter().enumerate() {
                        if i != j && (hops[room_node[o.id]] - 1.0).abs() < 0.5 {
                            lap[i * n + j] -= 1.0;
                            lap[i * n + i] += 1.0;
                        }
                    }
                }
                lap
            },
            |omega| weighted_room_laplacian(&d.nodes, &d.edges, &adj, &rooms, omega),
        );
        let mut eigenvalues = jacobi(laplacian, n);
        eigenvalues.sort_by(f64::total_cmp);
        eigenvalues[1]
    }

    fn sparse_lambda2(d: &Floor) -> f64 {
        let (adj, room_node) = crate::metrics::floor_graph(d);
        let rooms: Vec<&Room> = d.rooms.iter().filter(|r| r.alive).collect();
        RoomGraph::of_floor(d, &adj, &rooms, &room_node).lambda2()
    }

    /// Square grids have λ₂ twice, and nearly square ones two eigenvalues close to each other: the hard cases for Lanczos.
    #[test]
    #[expect(clippy::cast_precision_loss, reason = "grid sides are small")]
    fn grids_match_the_closed_form() {
        for (cols, rows) in [
            (2, 1),
            (3, 1),
            (50, 1),
            (2, 2),
            (8, 8),
            (20, 21),
            (30, 30),
            (60, 61),
        ] {
            let expected = 2.0 - 2.0 * (PI / cols.max(rows) as f64).cos();
            assert_close(
                grid(cols, rows).lambda2(),
                expected,
                &format!("{cols}x{rows}"),
            );
        }
    }

    #[test]
    fn floors_match_the_dense_solver() {
        let mut lambdas: Vec<(String, Params)> = Vec::new();
        for (name, base) in [
            ("app", params_of_size(Size::Medium)),
            ("rich", rich_of_size(Size::Medium)),
            ("large", rich_of_size(Size::Large)),
        ] {
            for proximity in [Proximity::Rng, Proximity::Delaunay] {
                let mut p = base.clone();
                p.proximity = proximity;
                lambdas.push((format!("{name} {proximity:?}"), p));
            }
        }
        for (name, p) in lambdas {
            for seed in 1..=3 {
                let mut d = generate(seed, &p);
                // The conductance is only read by the metrics here, so the same floor serves for all of them.
                for junction in [None, Some(1000.0), Some(1.0), Some(0.25)] {
                    d.params.junction = junction;
                    let what = format!("{name} seed {seed} ω {junction:?}");
                    assert_close(sparse_lambda2(&d), dense_lambda2(&d), &what);
                }
            }
        }
    }

    #[test]
    fn rooms_out_of_reach_give_zero() {
        let split = RoomGraph::new(
            4,
            vec![
                vec![(1, 1.0)],
                vec![(0, 1.0)],
                vec![(3, 1.0)],
                vec![(2, 1.0)],
            ],
        );
        assert!(split.lambda2().abs() < f64::EPSILON);
        assert!(RoomGraph::new(1, vec![Vec::new()]).lambda2().abs() < f64::EPSILON);
        assert!(RoomGraph::new(0, Vec::new()).lambda2().abs() < f64::EPSILON);

        // Junctions that carry nothing cut this floor in pieces.
        let mut p = rich_of_size(Size::Medium);
        p.p_t = 0.5;
        p.p_x = 0.4;
        p.delta = 1.0;
        let mut cut = 0;
        for seed in 1..=10 {
            let mut d = generate(seed, &p);
            d.params.junction = Some(0.0);
            let (sparse, dense) = (sparse_lambda2(&d), dense_lambda2(&d));
            assert!((sparse - dense).abs() < TOLERANCE, "{sparse} vs {dense}");
            cut += usize::from(sparse.abs() < f64::EPSILON);
        }
        assert!(cut > 0, "no floor was cut: the case is not covered");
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
}
