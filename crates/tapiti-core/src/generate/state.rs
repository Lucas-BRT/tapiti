//! The generator state and the moves that change it.

#[cfg(feature = "diagnostic-profile")]
use super::Duration;
use super::{
    Action, AtomicBool, Axes, BTreeMap, Bounded, Cancel, Candidate, Changes, Edge, HashMap,
    HashSet, Mulberry, Node, Opt, Ordering, Params, Port, Proximity, Rand, Room, SegRef,
    SpatialHash, TOUCH, V, add, bounded, box_gap_raw, candidates_for_indexed, corridor_region,
    cross, dir_of, dist, dot, exit_band, joint, len, mix_of, mul, pflat_min, pmap_min,
    polyline_length, region_of, region_shape_within, region_within, regions_may_be_within, seg_dir,
    segs_cross, shape_within, sub, trim_ends,
};

/// Rooms from which the proximity pairs are worth splitting over the threads.
const MIN_PARALLEL_ROOMS: usize = 128;
const RECENT_BLOCKERS: usize = 4;

#[cfg(feature = "diagnostic-profile")]
#[derive(Default)]
pub(super) struct TreeDiagnostics {
    pub(super) iterations: usize,
    pub(super) frontier_items_seen: usize,
    pub(super) max_frontier: usize,
    pub(super) fit_checks: usize,
    pub(super) open_candidates_seen: usize,
    pub(super) frontier_scan: Duration,
    pub(super) fit_time: Duration,
    pub(super) weighted_pick: Duration,
    pub(super) edge_update: Duration,
    pub(super) frontier_ensure: Duration,
    pub(super) graph_rebuild: Duration,
    pub(super) fallbacks: Vec<String>,
}

pub(super) struct Gen<'a> {
    pub(super) p: &'a Params,
    /// Set when the caller can stop the generation (see `Cancel`).
    pub(super) cancel: Option<Cancel>,
    pub(super) rng: Mulberry,
    pub(super) log: Vec<String>,
    pub(super) rooms: Vec<Room>,
    pub(super) nodes: Vec<Node>,
    pub(super) node_of_room: Vec<usize>,
    pub(super) edges: Vec<Edge>,
    pub(super) cache: HashMap<(usize, usize), Vec<Candidate>>,
    pub(super) statics: Vec<Candidate>,
    /// Currently valid direct-link or X-crossing option for each static candidate.
    pub(super) static_opts: Vec<Option<Opt>>,
    /// Currently valid T branches, ordered like the full room/port/edge/segment scan.
    pub(super) branch_opts: BTreeMap<(usize, usize, usize, usize), Opt>,
    /// Static candidates incident to each room, for localized port invalidation.
    pub(super) candidates_by_room: Vec<Vec<usize>>,
    /// `statics[i]` is known not to fit: edges and doors in use only grow while the cycles are added, so a candidate that does not fit never will.
    pub(super) no_fit: Vec<AtomicBool>,
    /// `statics[i]` can never become a crossing: its doors are taken or it already touches two corridors (both only grow).
    pub(super) no_cross: Vec<AtomicBool>,
    pub(super) exit_room: usize,
    /// Broad phase over the regions of `statics`, to find the candidates near a corridor that changed.
    pub(super) static_index: SpatialHash,
    /// Broad phase over the rooms and, kept up to date by `add_edge`/`split_edge`, over the corridor regions (a superset after a rollback: callers re-test exactly).
    pub(super) room_grid: SpatialHash,
    pub(super) edge_index: SpatialHash,
}

impl Gen<'_> {
    pub(super) fn pick_class(&mut self, ws: &[f64]) -> usize {
        let sum: f64 = ws.iter().sum();
        if sum <= 0.0 {
            return 0;
        }
        let mut x = self.rng.next() * sum;
        for (i, w) in ws.iter().enumerate() {
            x -= w;
            if x < 0.0 {
                return i;
            }
        }
        ws.len() - 1
    }

    pub(super) fn mix_of(&self, a: usize, b: usize) -> f64 {
        mix_of(self.p, &self.rooms, a, b)
    }

    fn junction_factor(&self) -> f64 {
        match self.p.junction {
            None => 1.0,
            Some(w) if !w.is_finite() || w <= 0.0 => 0.0,
            Some(w) => w / (1.0 + w),
        }
    }

    pub(super) fn t_weight(&self) -> f64 {
        let baseline = if self.p.topology.requirements().min_hub_degree > 0 {
            0.15
        } else {
            0.0
        };
        self.p.p_t.max(baseline) * self.junction_factor()
    }

    pub(super) fn x_weight(&self) -> f64 {
        let baseline = if self.p.topology.requirements().min_hub_degree >= 4 {
            0.12
        } else {
            0.0
        };
        self.p.p_x.max(baseline) * self.junction_factor()
    }

    pub(super) fn proximity_pairs(&self, kind: Proximity, near: f64) -> Vec<[usize; 2]> {
        if kind == Proximity::Delaunay {
            return delaunay_pairs(&self.rooms);
        }
        let d2 = |a: V, b: V| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2);
        let center = |i: usize| self.rooms[i].center;
        let n = self.rooms.len();
        let blocks = |i: usize, j: usize, k: usize, dij: f64| {
            if k == i || k == j {
                return false;
            }
            let (ci, cj, ck) = (center(i), center(j), center(k));
            if kind == Proximity::Rng {
                d2(ci, ck).max(d2(cj, ck)) < dij
            } else {
                d2(ck, mul(add(ci, cj), 0.5)) < dij / 4.0
            }
        };
        let ids: Vec<usize> = (0..n).collect();
        pflat_min(&ids, MIN_PARALLEL_ROOMS, |&i| {
            let mut out = Vec::new();
            // A pair is out as soon as any room blocks it, so the order of the search does not matter. Neighbouring pairs tend to be
            // blocked by the same rooms: trying the last blockers first spares almost every full scan.
            let mut recent = [i; RECENT_BLOCKERS];
            let mut oldest = 0;
            for j in (i + 1)..n {
                let dij = d2(center(i), center(j));
                if kind == Proximity::Near {
                    if dij <= near * near {
                        out.push([i, j]);
                    }
                    continue;
                }
                if recent.iter().any(|&k| blocks(i, j, k, dij)) {
                    continue;
                }
                if let Some(k) = (0..n).find(|&k| blocks(i, j, k, dij)) {
                    recent[oldest] = k;
                    oldest = (oldest + 1) % RECENT_BLOCKERS;
                } else {
                    out.push([i, j]);
                }
            }
            out
        })
    }

    /// Candidates for every pair in `pairs` not seen yet, worked out together: each depends only on the rooms, so they split over the threads.
    /// Whether the caller asked to stop: the long loops end, and the pipeline returns `None` after the phase.
    pub(super) fn stopped(&self) -> bool {
        self.cancel.as_ref().is_some_and(Cancel::is_cancelled)
    }

    pub(super) fn ensure(&mut self, pairs: &[[usize; 2]], room_index: &SpatialHash) {
        let mut missing: Vec<[usize; 2]> = pairs
            .iter()
            .copied()
            .filter(|[a, b]| !self.cache.contains_key(&(*a, *b)))
            .collect();
        missing.sort_unstable();
        missing.dedup();
        let (p, rooms, cancel) = (self.p, &self.rooms, &self.cancel);
        let found = pmap_min(&missing, 8, |[a, b]| {
            if cancel.as_ref().is_some_and(Cancel::is_cancelled) {
                return Vec::new();
            }
            candidates_for_indexed(p, rooms, *a, *b, 4, room_index)
        });
        for (pair, c) in missing.into_iter().zip(found) {
            self.cache.insert(pair.into(), c);
        }
    }

    pub(super) fn add_edge(
        &mut self,
        u: usize,
        v: usize,
        pts: Vec<V>,
        ends: [Option<Port>; 2],
    ) -> usize {
        let region = region_of(&pts, &ends, self.p);
        let id = self.edges.len();
        for p in ends.iter().flatten() {
            self.rooms[p.room].used.push(*p);
        }
        self.edges.push(Edge {
            id,
            u,
            v,
            pts,
            ends,
            region,
        });
        self.edge_index.insert_region(id, &self.edges[id].region);
        id
    }

    /// Whether door `p` keeps its exit band σ away from every door already used in its room (V3).
    pub(super) fn port_free(&self, p: &Port) -> bool {
        let pr = self.p;
        let mine = exit_band(p.p, p.k, pr, 0.0);
        self.rooms[p.room]
            .used
            .iter()
            .all(|q| !shape_within(&mine, &exit_band(q.p, q.k, pr, 0.0), pr.clear))
    }

    /// Whether a candidate fits what is already built (§7.4): free doors, and σ from every corridor.
    pub(super) fn fits_now(&self, c: &Candidate) -> bool {
        if !self.port_free(&c.ports[0]) || !self.port_free(&c.ports[1]) {
            return false;
        }
        self.edge_index
            .query_region(&c.region, self.p.clear)
            .into_iter()
            .all(|ei| {
                ei >= self.edges.len()
                    || !region_within(&c.region, &self.edges[ei].region, self.p.clear)
            })
    }

    /// `fits_now` of `statics[ci]`, remembering a no for good.
    pub(super) fn fits_cached(&self, ci: usize) -> bool {
        if self.no_fit[ci].load(Ordering::Relaxed) {
            return false;
        }
        let ok = self.fits_now(&self.statics[ci]);
        if !ok {
            self.no_fit[ci].store(true, Ordering::Relaxed);
        }
        ok
    }

    pub(super) fn degree(&self, r: usize) -> usize {
        self.rooms[r].used.len()
    }

    pub(super) fn locked_full(&self, r: usize) -> bool {
        r == self.exit_room && self.degree(r) >= usize::try_from(self.p.exit_doors).unwrap_or(0)
    }

    pub(super) fn weighted(&mut self, ws: &[f64]) -> Option<usize> {
        let sum: f64 = ws.iter().sum();
        if ws.is_empty() || sum <= 0.0 {
            return None;
        }
        let mut x = self.rng.next() * sum;
        for (i, w) in ws.iter().enumerate() {
            x -= w;
            if x < 0.0 {
                return Some(i);
            }
        }
        Some(ws.len() - 1)
    }

    /// Splits edge `e` at `h` on its segment `seg`: a junction node there, `e` up to it and a new edge on to where `e` went. Returns the junction.
    pub(super) fn split_edge(&mut self, e: usize, seg: usize, h: V) -> usize {
        let j = self.nodes.len();
        self.nodes.push(Node::Junction { p: Box::new(h) });
        let old_v = self.edges[e].v;
        let old_end = self.edges[e].ends[1];
        let mut first: Vec<V> = self.edges[e].pts[..=seg].to_vec();
        first.push(h);
        let mut second: Vec<V> = vec![h];
        second.extend_from_slice(&self.edges[e].pts[seg + 1..]);
        let end0 = self.edges[e].ends[0];
        let mut region = region_of(&first, &[end0, None], self.p);
        region.push(bounded(joint(h, self.p.width)));
        let tail_region = region_of(&second, &[None, old_end], self.p);
        let edge = &mut self.edges[e];
        edge.pts = first;
        edge.v = j;
        edge.ends = [end0, None];
        edge.region = region;
        let id = self.edges.len();
        self.edges.push(Edge {
            id,
            u: j,
            v: old_v,
            pts: second,
            ends: [None, old_end],
            region: tail_region,
        });
        self.edge_index.insert_region(e, &self.edges[e].region);
        self.edge_index.insert_region(id, &self.edges[id].region);
        j
    }

    /// Every corridor segment filed by axis (its direction mod 180°, in steps of 45°), each list in the order of the edges.
    pub(super) fn axes(&self) -> Axes {
        let mut out: Axes = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for e in &self.edges {
            for s in 0..e.pts.len() - 1 {
                let (a, b) = (e.pts[s], e.pts[s + 1]);
                let k = seg_dir(a, b);
                if k < 0 {
                    continue;
                }
                let sl = dist(a, b);
                let Ok(axis) = usize::try_from(k % 4) else {
                    continue;
                };
                out[axis].push(SegRef {
                    edge: e.id,
                    seg: s,
                    a,
                    ds: [(b[0] - a[0]) / sl, (b[1] - a[1]) / sl],
                    sl,
                });
            }
        }
        out
    }

    /// The indexed segments of only the edges changed by the last action.
    pub(super) fn axes_for_edges(&self, edge_ids: &[usize]) -> Axes {
        let mut out: Axes = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        let mut ids = edge_ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let e = &self.edges[id];
            for s in 0..e.pts.len() - 1 {
                let (a, b) = (e.pts[s], e.pts[s + 1]);
                let k = seg_dir(a, b);
                if k < 0 {
                    continue;
                }
                let sl = dist(a, b);
                let Ok(axis) = usize::try_from(k % 4) else {
                    continue;
                };
                out[axis].push(SegRef {
                    edge: e.id,
                    seg: s,
                    a,
                    ds: [(b[0] - a[0]) / sl, (b[1] - a[1]) / sl],
                    sl,
                });
            }
        }
        out
    }

    pub(super) fn room_of_node(&self, n: usize) -> Option<usize> {
        match self.nodes[n] {
            Node::Room { room } => Some(room),
            Node::Junction { .. } => None,
        }
    }

    /// T (§4.3): a straight arm from a free door of a room to a perpendicular corridor segment, met away from its ends.
    #[expect(
        clippy::too_many_lines,
        clippy::many_single_char_names,
        clippy::cast_sign_loss,
        reason = "T-junction arm geometry checks across room ports and perpendicular corridor segments"
    )]
    pub(super) fn branches_of(
        &self,
        r: &Room,
        axes: &Axes,
        edge_filter: Option<&HashSet<usize>>,
    ) -> Vec<Opt> {
        let mut out = Vec::new();
        let pr = self.p;
        // Two junctions on one corridor with arms on opposite sides keep σ between the arms only if they are w + σ apart.
        let margin = (pr.width / 2.0 + pr.seg).max(pr.width + pr.clear);
        {
            if !r.alive || r.leaf || self.locked_full(r.id) {
                return out;
            }
            // An arm is perpendicular to its segment, so where it meets the segment (`along`) is the door's own position along it:
            // a room whose box lies outside every segment's usable stretch (plus a hair of slack) has no branch at all.
            let [b0, b1] = [r.bounds.lo, r.bounds.hi];
            let corners = [b0, [b1[0], b0[1]], [b0[0], b1[1]], b1];
            let near = axes.iter().flatten().any(|sr| {
                let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                for c in corners {
                    let d = dot(sub(c, sr.a), sr.ds);
                    lo = lo.min(d);
                    hi = hi.max(d);
                }
                hi >= margin - 1e-3 && lo <= sr.sl - margin + 1e-3
            });
            if !near {
                return out;
            }
            // The doors in use only change when an edge is added, so the free ones are worked out once for the room, not once per segment.
            let mut free: Vec<bool> = vec![false; r.ports.len()];
            let mut free_known: Vec<bool> = vec![false; r.ports.len()];
            for (pi, p) in r.ports.iter().enumerate() {
                let u = dir_of(p.k);
                // Only a segment perpendicular to the door can take an arm: those of the axis a quarter turn from its direction, in the order the edges list them.
                for sr in &axes[((p.k + 2) % 4) as usize] {
                    if edge_filter.is_some_and(|ids| !ids.contains(&sr.edge)) {
                        continue;
                    }
                    let e = &self.edges[sr.edge];
                    let rooms_of_e = [self.room_of_node(e.u), self.room_of_node(e.v)];
                    if rooms_of_e.contains(&Some(r.id)) {
                        continue;
                    }
                    {
                        let (s, a, sl, ds) = (sr.seg, sr.a, sr.sl, sr.ds);
                        if dot(u, ds).abs() > 1e-6 {
                            continue;
                        }
                        let den = cross(u, ds);
                        let t = cross(sub(a, p.p), ds) / den;
                        let h = add(p.p, mul(u, t));
                        let along = dot(sub(h, a), ds);
                        if t < pr.exit + pr.width / 2.0 || along < margin || along > sl - margin {
                            continue;
                        }
                        if !free_known[pi] {
                            free_known[pi] = true;
                            free[pi] = self.port_free(p);
                        }
                        if !free[pi] {
                            continue;
                        }
                        let arm = [p.p, h];
                        let arm_out = corridor_region(
                            &trim_ends(&arm, 1.0, pr.width / 2.0 + pr.clear),
                            pr.width,
                        );
                        if region_shape_within(&arm_out, &r.shape, r.bounds, TOUCH) {
                            continue;
                        }
                        // What the corridor will occupy, door embedding included: the validator measures the stored region, not the part outside the room.
                        let mut embedded = arm.to_vec();
                        if p.embed > 0.0 {
                            let l = dist(arm[0], arm[1]);
                            embedded[0] = add(arm[0], mul(sub(arm[0], arm[1]), p.embed / l));
                        }
                        let arm_full = corridor_region(
                            &trim_ends(&embedded, 0.0, pr.width / 2.0 + pr.clear),
                            pr.width,
                        );
                        let mut ok = true;
                        for oi in self.room_grid.query_region(&arm_out, pr.clear) {
                            let o = &self.rooms[oi];
                            if o.alive
                                && o.id != r.id
                                && region_shape_within(&arm_out, &o.shape, o.bounds, pr.clear)
                            {
                                ok = false;
                                break;
                            }
                        }
                        if ok {
                            ok = self
                                .edge_index
                                .query_region(&arm_full, pr.clear)
                                .into_iter()
                                .all(|oi| {
                                    oi >= self.edges.len()
                                        || !region_within(
                                            &arm_full,
                                            &self.edges[oi].region,
                                            pr.clear,
                                        )
                                });
                        }
                        if ok && !pr.constraints.forbidden_zones.is_empty() {
                            ok = !pr.constraints.region_hits_forbidden(&arm_full, pr.clear);
                        }
                        if !ok {
                            continue;
                        }
                        // §4.4 between the new room and each room the corridor already reaches: straight distance and walk.
                        let to_u = polyline_length(&[&e.pts[..=s], &[h][..]].concat());
                        let to_v = polyline_length(&[&[h][..], &e.pts[s + 1..]].concat());
                        let reach: Vec<(usize, f64)> = [(e.u, t + to_u), (e.v, t + to_v)]
                            .into_iter()
                            .filter_map(|(n, w)| self.room_of_node(n).map(|room| (room, w)))
                            .collect();
                        if reach.iter().any(|(room, walk)| {
                            *walk < pr.min_len
                                || shape_within(&r.shape, &self.rooms[*room].shape, pr.min_len)
                        }) {
                            continue;
                        }
                        // Splitting the corridor hands each piece the validator's σ rule against the rooms it no longer touches: check both pieces as stored.
                        let first_pts = [&e.pts[..=s], &[h][..]].concat();
                        let second_pts = [&[h][..], &e.pts[s + 1..]].concat();
                        let mut first_region = region_of(&first_pts, &[e.ends[0], None], pr);
                        first_region.push(bounded(joint(h, pr.width)));
                        let tail_region = region_of(&second_pts, &[None, e.ends[1]], pr);
                        let too_close = |region: &[Bounded], own: Option<Port>| {
                            self.room_grid
                                .query_region(region, pr.clear)
                                .into_iter()
                                .any(|ri| {
                                    let o = &self.rooms[ri];
                                    o.alive
                                        && own.is_none_or(|q| q.room != ri)
                                        && region_shape_within(
                                            region,
                                            &o.shape,
                                            o.bounds,
                                            pr.clear - 1e-6,
                                        )
                                })
                        };
                        if too_close(&first_region, e.ends[0]) || too_close(&tail_region, e.ends[1])
                        {
                            continue;
                        }
                        let mix_w: f64 = reach
                            .iter()
                            .map(|(room, _)| self.mix_of(r.id, *room))
                            .product();
                        let cost = pr.cost_len * t + pr.cost_bend;
                        out.push(Opt {
                            weight: self.t_weight() * mix_w * (-cost).exp(),
                            act: Action::Branch {
                                room: r.id,
                                port_i: pi,
                                edge: e.id,
                                seg: s,
                                h,
                            },
                        });
                    }
                }
            }
        }
        out
    }

    /// X (§4.3): candidate `ci` crosses exactly one corridor, at right angles, away from both segments' ends: the crossing becomes a junction.
    #[expect(
        clippy::many_single_char_names,
        reason = "X-crossing segment endpoints and parameters (c, e, i, s, a, b, p, q, t, h)"
    )]
    pub(super) fn crossing(&self, ci: usize) -> Option<Action> {
        let pr = self.p;
        let c = &self.statics[ci];
        let hit: Vec<&Edge> = self
            .edge_index
            .query_region(&c.region, pr.clear)
            .into_iter()
            .filter(|&ei| ei < self.edges.len())
            .map(|ei| &self.edges[ei])
            .filter(|e| region_within(&c.region, &e.region, pr.clear))
            .collect();
        if hit.len() != 1 {
            if hit.len() > 1 {
                self.no_cross[ci].store(true, Ordering::Relaxed);
            }
            return None;
        }
        let e = hit[0];
        // Two junctions on one corridor with arms on opposite sides keep σ between the arms only if they are w + σ apart.
        let margin = (pr.width / 2.0 + pr.seg).max(pr.width + pr.clear);
        let cut = pr.width + pr.clear;
        for i in 0..c.pts.len() - 1 {
            for s in 0..e.pts.len() - 1 {
                let (a, b, p, q) = (c.pts[i], c.pts[i + 1], e.pts[s], e.pts[s + 1]);
                if !segs_cross(a, b, p, q) {
                    continue;
                }
                let (da, dp) = (sub(b, a), sub(q, p));
                if dot(da, dp).abs() > 1e-6 * len(da) * len(dp) {
                    return None;
                }
                let t = cross(sub(p, a), dp) / cross(da, dp);
                let h = add(a, mul(da, t));
                let along_c = t * len(da);
                let along_e = dot(sub(h, p), dp) / len(dp);
                if along_c < margin
                    || len(da) - along_c < margin
                    || along_e < margin
                    || len(dp) - along_e < margin
                {
                    return None;
                }
                // The rest of both must keep σ apart: test them with the crossing cut out.
                let with = |head: &[V], h: V, tail: bool| -> Vec<V> {
                    if tail {
                        [&[h][..], head].concat()
                    } else {
                        [head, &[h][..]].concat()
                    }
                };
                let c_a = corridor_region(
                    &trim_ends(&with(&c.pts[..=i], h, false), 0.0, cut),
                    pr.width,
                );
                let c_b = corridor_region(
                    &trim_ends(&with(&c.pts[i + 1..], h, true), cut, 0.0),
                    pr.width,
                );
                let e_a = corridor_region(
                    &trim_ends(&with(&e.pts[..=s], h, false), 0.0, cut),
                    pr.width,
                );
                let e_b = corridor_region(
                    &trim_ends(&with(&e.pts[s + 1..], h, true), cut, 0.0),
                    pr.width,
                );
                for x in [&c_a, &c_b] {
                    for y in [&e_a, &e_b] {
                        if region_within(x, y, pr.clear) {
                            return None;
                        }
                    }
                }
                let rooms_of_e = [self.room_of_node(e.u), self.room_of_node(e.v)];
                if rooms_of_e.contains(&Some(c.a)) || rooms_of_e.contains(&Some(c.b)) {
                    return None;
                }
                for ra in [c.a, c.b] {
                    for rb in rooms_of_e.iter().flatten() {
                        if shape_within(&self.rooms[ra].shape, &self.rooms[*rb].shape, pr.min_len) {
                            return None;
                        }
                    }
                }
                return Some(Action::Cross {
                    cand: ci,
                    edge: e.id,
                    i,
                    seg: s,
                    h,
                });
            }
        }
        None
    }

    pub(super) fn static_option(&self, ci: usize) -> Option<Opt> {
        let c = &self.statics[ci];
        if self.locked_full(c.a) || self.locked_full(c.b) {
            return None;
        }
        if self.fits_cached(ci) {
            Some(Opt {
                weight: c.weight,
                act: Action::Add(ci),
            })
        } else if self.x_weight() > 0.0 && !self.no_cross[ci].load(Ordering::Relaxed) {
            if self.port_free(&c.ports[0]) && self.port_free(&c.ports[1]) {
                self.crossing(ci).map(|act| Opt {
                    weight: c.weight * self.x_weight(),
                    act,
                })
            } else {
                self.no_cross[ci].store(true, Ordering::Relaxed);
                None
            }
        } else {
            None
        }
    }

    pub(super) const fn branch_key(opt: &Opt) -> Option<(usize, usize, usize, usize)> {
        match opt.act {
            Action::Branch {
                room,
                port_i,
                edge,
                seg,
                ..
            } => Some((room, port_i, edge, seg)),
            _ => None,
        }
    }

    /// Construct the option cache for a new cycle state.
    pub(super) fn rebuild_option_cache(&mut self) {
        let idx: Vec<usize> = (0..self.statics.len()).collect();
        self.static_opts = pmap_min(&idx, 128, |&ci| self.static_option(ci));
        self.candidates_by_room = vec![Vec::new(); self.rooms.len()];
        let cell = [self.p.cell_w, self.p.cell_h]
            .into_iter()
            .filter(|v| v.is_finite())
            .map(f64::abs)
            .fold(1.0, f64::max);
        self.static_index = SpatialHash::new(cell);
        for (ci, c) in self.statics.iter().enumerate() {
            self.candidates_by_room[c.a].push(ci);
            self.candidates_by_room[c.b].push(ci);
            self.static_index.insert_region(ci, &c.region);
        }
        self.branch_opts.clear();
        if self.t_weight() > 0.0 {
            let axes = self.axes();
            let per_room = pmap_min(&self.rooms, 16, |r| self.branches_of(r, &axes, None));
            for opts in per_room {
                for opt in opts {
                    if let Some(key) = Self::branch_key(&opt) {
                        self.branch_opts.insert(key, opt);
                    }
                }
            }
        }
    }

    pub(super) fn branch_arm_may_be_blocked(&self, port: &Port, h: V, region: &[Bounded]) -> bool {
        let pad = self.p.width / 2.0;
        let lo = [port.p[0].min(h[0]) - pad, port.p[1].min(h[1]) - pad];
        let hi = [port.p[0].max(h[0]) + pad, port.p[1].max(h[1]) + pad];
        region
            .iter()
            .any(|b| box_gap_raw(lo, hi, b.lo, b.hi) <= self.p.clear)
    }

    /// Recheck a cached T option against its target edge and the current whole floor.
    pub(super) fn branch_is_current(&self, opt: &Opt) -> bool {
        let Some((room, _, edge, _)) = Self::branch_key(opt) else {
            return false;
        };
        let axes = self.axes_for_edges(&[edge]);
        let current = self.branches_of(&self.rooms[room], &axes, None);
        let key = Self::branch_key(opt);
        current
            .iter()
            .any(|candidate| Self::branch_key(candidate) == key)
    }

    /// Update only options whose ports or nearby geometry could have changed.
    pub(super) fn refresh_option_cache(&mut self, changes: &Changes) {
        self.refresh_option_cache_tracking(changes, None, None);
    }

    /// Same as [`Self::refresh_option_cache`], optionally recording updated static indices
    /// and branch keys for callers maintaining a lazy max-heap (e.g. `β_max`).
    pub(super) fn refresh_option_cache_tracking(
        &mut self,
        changes: &Changes,
        dirty_statics: Option<&mut Vec<usize>>,
        dirty_branches: Option<&mut Vec<(usize, usize, usize, usize)>>,
    ) {
        self.refresh_static_options(changes, dirty_statics);
        if self.t_weight() > 0.0 {
            self.drop_stale_branches(changes);
            self.add_new_branches(changes, dirty_branches);
        }
    }

    fn refresh_static_options(
        &mut self,
        changes: &Changes,
        mut dirty_statics: Option<&mut Vec<usize>>,
    ) {
        let mut dirty_ids: Vec<usize> = Vec::new();
        for &room in &changes.rooms {
            dirty_ids.extend_from_slice(&self.candidates_by_room[room]);
        }
        for &edge in &changes.edges {
            let region = &self.edges[edge].region;
            for ci in self.static_index.query_region(region, self.p.clear) {
                if regions_may_be_within(&self.statics[ci].region, region, self.p.clear) {
                    dirty_ids.push(ci);
                }
            }
        }
        dirty_ids.sort_unstable();
        dirty_ids.dedup();
        let refreshed = pmap_min(&dirty_ids, 128, |&ci| (ci, self.static_option(ci)));
        for (ci, opt) in refreshed {
            if let Some(out) = dirty_statics.as_deref_mut()
                && opt.is_some()
            {
                out.push(ci);
            }
            self.static_opts[ci] = opt;
        }
    }

    fn drop_stale_branches(&mut self, changes: &Changes) {
        let changed_edges: HashSet<usize> = changes.edges.iter().copied().collect();
        let changed_rooms: HashSet<usize> = changes.rooms.iter().copied().collect();
        let mut remove = Vec::new();
        for (&key, opt) in &self.branch_opts {
            let Action::Branch {
                room,
                port_i,
                edge,
                h,
                ..
            } = opt.act
            else {
                continue;
            };
            let port = self.rooms[room].ports[port_i];
            if changed_edges.contains(&edge) {
                remove.push(key);
                continue;
            }
            if changed_rooms.contains(&room) && (self.locked_full(room) || !self.port_free(&port)) {
                remove.push(key);
                continue;
            }
            let nearby = changes.edges.iter().any(|&changed| {
                self.branch_arm_may_be_blocked(&port, h, &self.edges[changed].region)
            });
            if nearby && !self.branch_is_current(opt) {
                remove.push(key);
            }
        }
        for key in remove {
            self.branch_opts.remove(&key);
        }
    }

    fn add_new_branches(
        &mut self,
        changes: &Changes,
        mut dirty_branches: Option<&mut Vec<(usize, usize, usize, usize)>>,
    ) {
        let axes = self.axes_for_edges(&changes.edges);
        let segment_count: usize = axes.iter().map(Vec::len).sum();
        let estimated_work = self
            .rooms
            .len()
            .saturating_mul(segment_count)
            .saturating_mul(8);
        let mut segs: Vec<&SegRef> = Vec::new();
        for axis in &axes {
            segs.extend(axis.iter());
        }
        let new_branches = if estimated_work >= 4096 {
            // `axes` holds only the segments of `changes.edges`, so no edge filter is needed.
            pflat_min(&self.rooms, 64, |r| {
                if !r.alive || r.leaf || self.locked_full(r.id) {
                    return Vec::new();
                }
                self.branches_of(r, &axes, None)
            })
        } else {
            let mut out = Vec::new();
            for r in &self.rooms {
                if !r.alive || r.leaf || self.locked_full(r.id) {
                    continue;
                }
                let margin = (self.p.width / 2.0 + self.p.seg).max(self.p.width + self.p.clear);
                let [b0, b1] = [r.bounds.lo, r.bounds.hi];
                let near = segs.iter().any(|sr| {
                    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
                    for c in [b0, [b1[0], b0[1]], [b0[0], b1[1]], b1] {
                        let d = dot(sub(c, sr.a), sr.ds);
                        lo = lo.min(d);
                        hi = hi.max(d);
                    }
                    hi >= margin - 1e-3 && lo <= sr.sl - margin + 1e-3
                });
                if near {
                    out.extend(self.branches_of(r, &axes, None));
                }
            }
            out
        };
        for opts in new_branches {
            if let Some(key) = Self::branch_key(&opts) {
                if let Some(out) = dirty_branches.as_deref_mut() {
                    out.push(key);
                }
                self.branch_opts.insert(key, opts);
            }
        }
    }

    /// The cached list keeps the same static/room/port/edge/segment order as a full scan.
    pub(super) fn options(&self) -> Vec<Opt> {
        let mut out: Vec<Opt> = self.static_opts.iter().filter_map(|opt| *opt).collect();
        out.extend(self.branch_opts.values().copied());
        out
    }

    pub(super) fn apply(&mut self, act: Action) -> Changes {
        let (edges, rooms) = match act {
            Action::Add(ci) => {
                let c = self.statics[ci].clone();
                let id = self.add_edge(
                    self.node_of_room[c.a],
                    self.node_of_room[c.b],
                    c.pts,
                    [Some(c.ports[0]), Some(c.ports[1])],
                );
                (vec![id], vec![c.a, c.b])
            }
            Action::Branch {
                room,
                port_i,
                edge,
                seg,
                h,
            } => {
                let port = self.rooms[room].ports[port_i];
                let tail = self.edges.len();
                let j = self.split_edge(edge, seg, h);
                let arm = self.add_edge(
                    self.node_of_room[room],
                    j,
                    vec![port.p, h],
                    [Some(port), None],
                );
                (vec![edge, tail, arm], vec![room])
            }
            Action::Cross {
                cand,
                edge,
                i,
                seg,
                h,
            } => {
                let c = self.statics[cand].clone();
                let tail = self.edges.len();
                let j = self.split_edge(edge, seg, h);
                let first: Vec<V> = [&c.pts[..=i], &[h][..]].concat();
                let second: Vec<V> = [&[h][..], &c.pts[i + 1..]].concat();
                let left =
                    self.add_edge(self.node_of_room[c.a], j, first, [Some(c.ports[0]), None]);
                let right =
                    self.add_edge(j, self.node_of_room[c.b], second, [None, Some(c.ports[1])]);
                (vec![edge, tail, left, right], vec![c.a, c.b])
            }
        };
        Changes { edges, rooms }
    }
}

/// Deterministic 2D Bowyer-Watson Delaunay triangulation of room centers.
///
/// Uses a tiny deterministic coordinate jitter (1e-7 of span) solely inside the circumcircle
/// test so regular grids with co-circular 4-tuples or collinear rooms stay in general position
/// without moving any room geometry.
#[expect(
    clippy::cast_precision_loss,
    clippy::manual_midpoint,
    reason = "deterministic index hashing and plain +, -, *, / float arithmetic across platforms"
)]
fn delaunay_pairs(rooms: &[Room]) -> Vec<[usize; 2]> {
    let n = rooms.len();
    if n < 2 {
        return Vec::new();
    }
    if n == 2 {
        return vec![[0, 1]];
    }
    let (mut min_x, mut min_y) = (f64::INFINITY, f64::INFINITY);
    let (mut max_x, mut max_y) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for r in rooms {
        min_x = min_x.min(r.center[0]);
        min_y = min_y.min(r.center[1]);
        max_x = max_x.max(r.center[0]);
        max_y = max_y.max(r.center[1]);
    }
    let span = (max_x - min_x).max(max_y - min_y).max(1.0);
    let jitter = span * 1e-7;
    let mut pts: Vec<V> = Vec::with_capacity(n + 3);
    for (i, r) in rooms.iter().enumerate() {
        let h1 = ((i.wrapping_mul(2_654_435_761) ^ 0x9e37_79b9) & 0xffff) as f64 / 65536.0 - 0.5;
        let h2 = ((i.wrapping_mul(2_246_822_519) ^ 0x85eb_ca6b) & 0xffff) as f64 / 65536.0 - 0.5;
        pts.push([r.center[0] + h1 * jitter, r.center[1] + h2 * jitter]);
    }
    let cx = (min_x + max_x) / 2.0;
    let cy = (min_y + max_y) / 2.0;
    pts.push([cx - 20.0 * span, cy - 10.0 * span]);
    pts.push([cx + 20.0 * span, cy - 10.0 * span]);
    pts.push([cx, cy + 25.0 * span]);

    let orient = |a: V, b: V, c: V| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let in_circle = |a: V, b: V, c: V, p: V| {
        let (ax, ay) = (a[0] - p[0], a[1] - p[1]);
        let (bx, by) = (b[0] - p[0], b[1] - p[1]);
        let (cx, cy) = (c[0] - p[0], c[1] - p[1]);
        let al = ax * ax + ay * ay;
        let bl = bx * bx + by * by;
        let cl = cx * cx + cy * cy;
        let det = ax * (by * cl - bl * cy) - ay * (bx * cl - bl * cx) + al * (bx * cy - by * cx);
        if orient(a, b, c) >= 0.0 {
            det > 0.0
        } else {
            det < 0.0
        }
    };

    let mut tris: Vec<[usize; 3]> = vec![[n, n + 1, n + 2]];
    for p_idx in 0..n {
        let p = pts[p_idx];
        let mut bad = Vec::new();
        let mut keep = Vec::with_capacity(tris.len());
        for t in tris {
            if in_circle(pts[t[0]], pts[t[1]], pts[t[2]], p) {
                bad.push(t);
            } else {
                keep.push(t);
            }
        }
        let mut boundary: Vec<(usize, usize)> = Vec::new();
        for t in &bad {
            for edge in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
                if let Some(pos) = boundary
                    .iter()
                    .position(|&(u, v)| u == edge.1 && v == edge.0)
                {
                    boundary.swap_remove(pos);
                } else {
                    boundary.push(edge);
                }
            }
        }
        for (u, v) in boundary {
            if orient(pts[u], pts[v], p) >= 0.0 {
                keep.push([u, v, p_idx]);
            } else {
                keep.push([v, u, p_idx]);
            }
        }
        tris = keep;
    }

    let mut pairs: Vec<[usize; 2]> = Vec::new();
    for t in tris {
        if t[0] >= n || t[1] >= n || t[2] >= n {
            continue;
        }
        for [u, v] in [[t[0], t[1]], [t[1], t[2]], [t[2], t[0]]] {
            let pair = if u < v { [u, v] } else { [v, u] };
            pairs.push(pair);
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    pairs
}
