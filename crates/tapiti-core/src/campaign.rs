//! Multi-floor campaigns (`docs/model.md` §10): linked floors with aligned vertical connections.

use crate::constraints::{PinnedRoom, Role};
use crate::generate::Floor;
use crate::geom::V;
use crate::params::{Params, ShapeClass};
use crate::stage::stage;
use serde::{Deserialize, Serialize};

/// How vertical transitions connect consecutive floors of a campaign.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VerticalLinkMode {
    /// Each floor's exit aligns with the next floor's entrance.
    #[default]
    StairPairs,
    /// All floors share one vertical shaft position anchored on floor 0.
    ElevatorShafts,
}

/// Multi-floor campaign configuration stored in Λ.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CampaignSpec {
    /// Number of floors in the campaign (`1..=16`).
    pub floors: usize,
    pub link_mode: VerticalLinkMode,
}

impl Default for CampaignSpec {
    fn default() -> Self {
        Self {
            floors: 1,
            link_mode: VerticalLinkMode::StairPairs,
        }
    }
}

/// A stair or elevator edge joining two rooms on consecutive floors.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerticalLink {
    pub from_floor: usize,
    pub from_room: usize,
    pub to_floor: usize,
    pub to_room: usize,
    pub kind: VerticalLinkMode,
    pub anchor: V,
}

/// A complete multi-floor campaign generated deterministically from one seed and Λ.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Campaign {
    pub seed: u32,
    pub floors: Vec<Floor>,
    pub links: Vec<VerticalLink>,
    pub violations: Vec<String>,
}

const fn derive_floor_seed(seed: u32, floor_index: usize) -> u32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "floor index is bounded to 1..=16"
    )]
    let mixed = seed
        .wrapping_add((floor_index as u32).wrapping_mul(0x9e37_79b9))
        .wrapping_mul(0x85eb_ca6b);
    mixed ^ (mixed >> 13)
}

/// Generates a deterministic campaign of `params.campaign.floors.clamp(1, 16)` connected floors.
#[must_use]
pub fn generate_campaign(seed: u32, params: &Params, attempts: u32) -> Campaign {
    let count = params.campaign.floors.clamp(1, 16);
    let link_mode = params.campaign.link_mode;
    let mut floors: Vec<Floor> = Vec::with_capacity(count);
    let mut links: Vec<VerticalLink> = Vec::with_capacity(count.saturating_sub(1));
    let mut violations: Vec<String> = Vec::new();

    let first = stage(seed, params, attempts);
    for v in &first.violations {
        violations.push(format!("floor 1: {v}"));
    }
    floors.push(first.d);

    let shaft_rect = if link_mode == VerticalLinkMode::ElevatorShafts {
        floors[0]
            .exit
            .or(floors[0].entrance)
            .and_then(|id| floors[0].rooms.get(id))
            .map(|r| r.rect)
    } else {
        None
    };

    for idx in 1..count {
        let prev = &floors[idx - 1];
        let from_room = prev.exit.unwrap_or_else(|| prev.origin());
        let anchor_rect = shaft_rect.unwrap_or_else(|| {
            prev.rooms
                .get(from_room)
                .map_or_else(|| prev.rooms[prev.origin()].rect, |r| r.rect)
        });

        let mut next_params = params.clone();
        next_params
            .constraints
            .pinned_rooms
            .retain(|r| r.role != Some(Role::Entrance));
        next_params.constraints.pinned_rooms.push(PinnedRoom {
            label: Some(match link_mode {
                VerticalLinkMode::StairPairs => format!("Stairs from floor {idx}"),
                VerticalLinkMode::ElevatorShafts => "Elevator shaft".to_string(),
            }),
            cls: ShapeClass::Rect,
            rect: anchor_rect,
            shape: None,
            role: Some(Role::Entrance),
        });

        let floor_seed = derive_floor_seed(seed, idx);
        let staged = stage(floor_seed, &next_params, attempts);
        for v in &staged.violations {
            violations.push(format!("floor {}: {v}", idx + 1));
        }

        let to_room = staged.d.entrance.unwrap_or_else(|| staged.d.origin());
        let anchor = staged.d.rooms.get(to_room).map_or([0.0, 0.0], |r| r.center);
        links.push(VerticalLink {
            from_floor: idx - 1,
            from_room,
            to_floor: idx,
            to_room,
            kind: link_mode,
            anchor,
        });
        floors.push(staged.d);
    }

    validate_campaign_links(&floors, &links, &mut violations);

    Campaign {
        seed,
        floors,
        links,
        violations,
    }
}

fn validate_campaign_links(floors: &[Floor], links: &[VerticalLink], out: &mut Vec<String>) {
    if floors.len() <= 1 {
        return;
    }
    for f in 0..(floors.len() - 1) {
        let Some(link) = links
            .iter()
            .find(|l| l.from_floor == f && l.to_floor == f + 1)
        else {
            out.push(format!(
                "C1 campaign missing vertical link between floor {} and floor {}",
                f + 1,
                f + 2
            ));
            continue;
        };
        let valid_from = floors[f].rooms.get(link.from_room).is_some_and(|r| r.alive);
        let valid_to = floors[f + 1]
            .rooms
            .get(link.to_room)
            .is_some_and(|r| r.alive);
        if !valid_from || !valid_to {
            out.push(format!(
                "C1 campaign vertical link between floor {} and floor {} points to an inactive room",
                f + 1,
                f + 2
            ));
        }
    }
}
