//! Optional deterministic progression layer: zones, semantic room tags, lock-and-key pairs, and V7 solvability check.

use crate::generate::{Floor, Node, Role, room_hops};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};

/// Configuration for the optional gameplay progression layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ProgressionSpec {
    /// Enables deterministic zone assignment, room tags, and lock-and-key placement.
    pub enabled: bool,
    /// Number of progression zones to partition the floor into (`1..=8`).
    pub zones: usize,
    /// Maximum number of bridge lock-and-key pairs to place (`0..=6`).
    pub max_locks: usize,
}

impl Default for ProgressionSpec {
    fn default() -> Self {
        Self {
            enabled: false,
            zones: 3,
            max_locks: 2,
        }
    }
}

/// Semantic gameplay tag assigned to a room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RoomTag {
    Standard,
    Entrance,
    Exit,
    Boss,
    Treasure,
    Hub,
    Key,
    Safe,
}

/// A named progression zone grouping rooms by graph depth from the entrance.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Zone {
    pub id: usize,
    pub name: String,
    pub room_count: usize,
}

/// A locked corridor edge and the room holding its matching key.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockKey {
    pub id: usize,
    pub edge_id: usize,
    pub key_room: usize,
    pub gated_rooms: Vec<usize>,
}

/// Progression metadata attached to a [`Floor`] when `params.progression.enabled` is true.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Progression {
    pub zones: Vec<Zone>,
    /// Zone index per room ID (`0` for non-alive rooms).
    pub room_zone: Vec<usize>,
    /// Semantic tag per room ID.
    pub room_tags: Vec<RoomTag>,
    pub locks: Vec<LockKey>,
}

const ZONE_NAMES: [&str; 8] = [
    "Entry Wing",
    "Outer Halls",
    "Inner Chambers",
    "Deep Vaults",
    "Lower Sanctum",
    "Abyssal Reach",
    "Ancient Core",
    "Final Threshold",
];

fn build_graph(floor: &Floor) -> (Vec<Vec<(usize, usize)>>, Vec<usize>) {
    let mut adj: Vec<Vec<(usize, usize)>> = vec![Vec::new(); floor.nodes.len()];
    for e in &floor.edges {
        adj[e.u].push((e.v, e.id));
        adj[e.v].push((e.u, e.id));
    }
    let mut room_node = vec![usize::MAX; floor.rooms.len()];
    for (ni, node) in floor.nodes.iter().enumerate() {
        if let Node::Room { room } = node {
            room_node[*room] = ni;
        }
    }
    (adj, room_node)
}

fn reachable_nodes(
    node_count: usize,
    adj: &[Vec<(usize, usize)>],
    start: usize,
    blocked_edges: &HashSet<usize>,
) -> Vec<bool> {
    let mut seen = vec![false; node_count];
    if start >= node_count {
        return seen;
    }
    seen[start] = true;
    let mut q = VecDeque::from([start]);
    while let Some(u) = q.pop_front() {
        for &(v, eid) in &adj[u] {
            if !blocked_edges.contains(&eid) && !seen[v] {
                seen[v] = true;
                q.push_back(v);
            }
        }
    }
    seen
}

/// Deterministically derives zones, semantic room tags, and solvable lock-and-key pairs.
#[must_use]
pub fn build_progression(floor: &Floor) -> Progression {
    let (adj, room_node) = build_graph(floor);
    let origin = floor.origin();
    let start_node = room_node.get(origin).copied().unwrap_or(0);
    let hops = if start_node < floor.nodes.len() {
        room_hops(&floor.nodes, &floor.edges, start_node)
    } else {
        vec![0.0; floor.nodes.len()]
    };

    let mut alive_rooms: Vec<usize> = floor
        .rooms
        .iter()
        .filter(|r| r.alive)
        .map(|r| r.id)
        .collect();
    alive_rooms.sort_by(|&a, &b| {
        let ha = room_node
            .get(a)
            .and_then(|&n| hops.get(n))
            .copied()
            .unwrap_or(f64::INFINITY);
        let hb = room_node
            .get(b)
            .and_then(|&n| hops.get(n))
            .copied()
            .unwrap_or(f64::INFINITY);
        ha.total_cmp(&hb).then_with(|| a.cmp(&b))
    });

    let zone_count = floor
        .params
        .progression
        .zones
        .clamp(1, ZONE_NAMES.len())
        .min(alive_rooms.len().max(1));
    let mut room_zone = vec![0usize; floor.rooms.len()];
    let mut zone_counts = vec![0usize; zone_count];
    let total = alive_rooms.len().max(1);
    for (rank, &room_id) in alive_rooms.iter().enumerate() {
        let z = (rank * zone_count) / total;
        room_zone[room_id] = z;
        zone_counts[z] += 1;
    }
    let zones: Vec<Zone> = (0..zone_count)
        .map(|id| Zone {
            id,
            name: ZONE_NAMES[id].to_string(),
            room_count: zone_counts[id],
        })
        .collect();

    let mut room_tags = assign_semantic_tags(floor, &alive_rooms, &room_node, &hops, zone_count);
    let locks = place_locks(
        floor,
        &adj,
        &room_node,
        start_node,
        &hops,
        &alive_rooms,
        &mut room_tags,
    );

    Progression {
        zones,
        room_zone,
        room_tags,
        locks,
    }
}

fn assign_semantic_tags(
    floor: &Floor,
    alive_rooms: &[usize],
    room_node: &[usize],
    hops: &[f64],
    zone_count: usize,
) -> Vec<RoomTag> {
    let mut room_tags = vec![RoomTag::Standard; floor.rooms.len()];
    for r in &floor.rooms {
        match r.role {
            Role::Entrance => room_tags[r.id] = RoomTag::Entrance,
            Role::Exit => room_tags[r.id] = RoomTag::Exit,
            Role::Plain => {}
        }
    }
    let main_rooms: Vec<usize> = floor
        .main_path
        .iter()
        .filter_map(|&n| match floor.nodes.get(n) {
            Some(Node::Room { room }) => Some(*room),
            _ => None,
        })
        .collect();
    if let Some(&boss_id) = main_rooms
        .iter()
        .rev()
        .find(|&&id| room_tags[id] == RoomTag::Standard)
    {
        room_tags[boss_id] = RoomTag::Boss;
    }
    if let Some(hub_id) = alive_rooms
        .iter()
        .copied()
        .filter(|&id| room_tags[id] == RoomTag::Standard && floor.rooms[id].used.len() >= 3)
        .max_by(|&a, &b| {
            floor.rooms[a]
                .used
                .len()
                .cmp(&floor.rooms[b].used.len())
                .then_with(|| b.cmp(&a))
        })
    {
        room_tags[hub_id] = RoomTag::Hub;
    }
    if main_rooms.len() >= 5 {
        let mid = main_rooms[main_rooms.len() / 2];
        if room_tags[mid] == RoomTag::Standard {
            room_tags[mid] = RoomTag::Safe;
        }
    }
    let mut leaves: Vec<usize> = alive_rooms
        .iter()
        .copied()
        .filter(|&id| {
            room_tags[id] == RoomTag::Standard
                && (floor.rooms[id].leaf || floor.rooms[id].used.len() == 1)
        })
        .collect();
    leaves.sort_by(|&a, &b| {
        let ha = hops.get(room_node[a]).copied().unwrap_or(0.0);
        let hb = hops.get(room_node[b]).copied().unwrap_or(0.0);
        hb.total_cmp(&ha).then_with(|| a.cmp(&b))
    });
    for &treasure_id in leaves.iter().take(zone_count.max(1)) {
        room_tags[treasure_id] = RoomTag::Treasure;
    }
    room_tags
}

fn place_locks(
    floor: &Floor,
    adj: &[Vec<(usize, usize)>],
    room_node: &[usize],
    start_node: usize,
    hops: &[f64],
    alive_rooms: &[usize],
    room_tags: &mut [RoomTag],
) -> Vec<LockKey> {
    let max_locks = floor.params.progression.max_locks.min(6);
    if max_locks == 0 || start_node >= floor.nodes.len() {
        return Vec::new();
    }
    let mut locks: Vec<LockKey> = Vec::new();
    let mut blocked: HashSet<usize> = HashSet::new();
    let mut used_key_rooms: HashSet<usize> = HashSet::new();

    for lock_id in 0..max_locks {
        let reachable_now = reachable_nodes(floor.nodes.len(), adj, start_node, &blocked);
        let mut best_edge: Option<(usize, Vec<usize>, usize)> = None;

        for e in &floor.edges {
            if blocked.contains(&e.id) || !(reachable_now[e.u] && reachable_now[e.v]) {
                continue;
            }
            let mut trial = blocked.clone();
            trial.insert(e.id);
            let after = reachable_nodes(floor.nodes.len(), adj, start_node, &trial);
            let gated: Vec<usize> = alive_rooms
                .iter()
                .copied()
                .filter(|&r| {
                    let n = room_node[r];
                    n < floor.nodes.len() && reachable_now[n] && !after[n]
                })
                .collect();
            if gated.is_empty() {
                continue;
            }
            // Prefer bridges gating the exit, boss, treasure, or a rich sub-branch, without gating the entire map.
            let remaining = alive_rooms
                .iter()
                .filter(|&&r| {
                    let n = room_node[r];
                    n < floor.nodes.len() && after[n] && r != floor.origin()
                })
                .count();
            if remaining == 0 {
                continue;
            }
            let has_exit = gated.iter().any(|&r| floor.exit == Some(r));
            let has_treasure = gated.iter().any(|&r| room_tags[r] == RoomTag::Treasure);
            let score = gated.len() + usize::from(has_exit) * 100 + usize::from(has_treasure) * 20;
            let replace = match &best_edge {
                None => true,
                Some((best_id, _, best_score)) => {
                    score > *best_score || (score == *best_score && e.id < *best_id)
                }
            };
            if replace {
                best_edge = Some((e.id, gated, score));
            }
        }

        let Some((edge_id, gated_rooms, _)) = best_edge else {
            break;
        };
        let mut trial = blocked.clone();
        trial.insert(edge_id);
        let after = reachable_nodes(floor.nodes.len(), adj, start_node, &trial);

        let key_room = alive_rooms
            .iter()
            .copied()
            .filter(|&r| {
                let n = room_node[r];
                n < floor.nodes.len()
                    && after[n]
                    && r != floor.origin()
                    && floor.exit != Some(r)
                    && !used_key_rooms.contains(&r)
            })
            .max_by(|&a, &b| {
                let pref = |r: usize| match room_tags[r] {
                    RoomTag::Standard | RoomTag::Treasure => 2u8,
                    RoomTag::Safe | RoomTag::Hub => 1u8,
                    _ => 0u8,
                };
                pref(a)
                    .cmp(&pref(b))
                    .then_with(|| {
                        let ha = hops.get(room_node[a]).copied().unwrap_or(0.0);
                        let hb = hops.get(room_node[b]).copied().unwrap_or(0.0);
                        ha.total_cmp(&hb)
                    })
                    .then_with(|| b.cmp(&a))
            });

        let Some(key_room) = key_room else {
            break;
        };
        blocked.insert(edge_id);
        used_key_rooms.insert(key_room);
        if matches!(room_tags[key_room], RoomTag::Standard | RoomTag::Treasure) {
            room_tags[key_room] = RoomTag::Key;
        }
        locks.push(LockKey {
            id: lock_id,
            edge_id,
            key_room,
            gated_rooms,
        });
    }
    locks
}

/// Rule V7: simulates key-gated traversal from the entrance and verifies no alive room is softlocked.
#[must_use]
pub fn validate_progression(floor: &Floor, prog: &Progression) -> Vec<String> {
    let mut violations = Vec::new();
    let (adj, room_node) = build_graph(floor);
    let origin = floor.origin();
    let Some(&start_node) = room_node.get(origin) else {
        return violations;
    };
    if start_node >= floor.nodes.len() {
        return violations;
    }

    let mut locked_edges: HashSet<usize> = prog.locks.iter().map(|l| l.edge_id).collect();
    let mut seen = vec![false; floor.nodes.len()];
    loop {
        seen = reachable_nodes(floor.nodes.len(), &adj, start_node, &locked_edges);
        let mut unlocked_any = false;
        for lock in &prog.locks {
            if locked_edges.contains(&lock.edge_id)
                && room_node
                    .get(lock.key_room)
                    .is_some_and(|&n| n < seen.len() && seen[n])
            {
                locked_edges.remove(&lock.edge_id);
                unlocked_any = true;
            }
        }
        if !unlocked_any {
            break;
        }
    }

    for r in floor.rooms.iter().filter(|r| r.alive) {
        let reached = room_node
            .get(r.id)
            .is_some_and(|&n| n < seen.len() && seen[n]);
        if !reached {
            violations.push(format!(
                "V7 progression softlock: room {} is unreachable with available keys",
                r.id
            ));
        }
    }
    violations
}
