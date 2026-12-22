//! Creative high-level presets shared by the desktop app, browser lab, and CLI.

use serde::Serialize;
use tapiti_core::params::{
    ByClass, GrowthStart, Layout, Params, Proximity, Size, TopologyProfile, params_of_size,
};

/// Metadata describing one built-in creative preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preset {
    pub slug: &'static str,
    pub name: &'static str,
    pub summary: &'static str,
    pub default_size: &'static str,
}

const PRESETS: [Preset; 7] = [
    Preset {
        slug: "classic",
        name: "Classic dungeon",
        summary: "Balanced rectangular grid with moderate loops and leaf chambers.",
        default_size: "medium",
    },
    Preset {
        slug: "catacomb",
        name: "Linear catacomb",
        summary: "Deep spine with side branches, low cycle density, and long walks.",
        default_size: "medium",
    },
    Preset {
        slug: "fortress",
        name: "Looping fortress",
        summary: "Orthogonal halls, high connectivity, and redundant paths to the exit.",
        default_size: "medium",
    },
    Preset {
        slug: "cavern",
        name: "Organic cavern",
        summary: "Free-grown rooms of varied shapes with 45-degree diagonals.",
        default_size: "medium",
    },
    Preset {
        slug: "archipelago",
        name: "Archipelago",
        summary: "Grown room islands joined by bridges with redundant exit routes.",
        default_size: "large",
    },
    Preset {
        slug: "central-hub",
        name: "Central hub",
        summary: "Octagonal and star rooms radiating from a high-degree junction hub.",
        default_size: "medium",
    },
    Preset {
        slug: "labyrinth",
        name: "Tight labyrinth",
        summary: "Narrow winding corridors with W detours and dense dead-end chambers.",
        default_size: "medium",
    },
];

/// Returns all built-in creative presets in display order.
#[must_use]
pub const fn presets() -> &'static [Preset] {
    &PRESETS
}

/// Finds a built-in preset by its URL/CLI slug.
#[must_use]
pub fn preset_by_slug(slug: &str) -> Option<Preset> {
    PRESETS.iter().copied().find(|p| p.slug == slug)
}

/// Builds the Λ vector for `slug` at `size`, or `None` if `slug` is unknown.
#[must_use]
#[expect(
    clippy::too_many_lines,
    reason = "declarative creative preset definitions"
)]
pub fn preset_params(slug: &str, size: Size) -> Option<Params> {
    let mut p = params_of_size(size);
    match slug {
        "classic" => {}
        "catacomb" => {
            p.delta = 0.08;
            p.topology.profile = TopologyProfile::Backbone;
            p.weights = ByClass {
                rect: 0.7,
                disc: 0.0,
                oct: 0.2,
                l: 0.1,
                star: 0.0,
            };
            p.progression.enabled = true;
            p.progression.zones = 4;
            p.progression.max_locks = 2;
        }
        "fortress" => {
            p.m = 4;
            p.delta = 0.55;
            p.topology.profile = TopologyProfile::RedundantExit;
            p.exit_doors = 2;
            p.p_t = 0.2;
            p.weights = ByClass {
                rect: 0.65,
                disc: 0.0,
                oct: 0.25,
                l: 0.1,
                star: 0.0,
            };
        }
        "cavern" => {
            p.layout = Layout::Growth;
            p.m = 8;
            p.proximity = Proximity::Delaunay;
            p.delta = 0.35;
            p.growth.cluster = 0.35;
            p.growth.reach = 1.2;
            p.weights = ByClass {
                rect: 0.15,
                disc: 0.4,
                oct: 0.25,
                l: 0.2,
                star: 0.0,
            };
            p.leaf_classes = ByClass {
                rect: 0.2,
                disc: 0.5,
                oct: 0.3,
                l: 0.0,
                star: 0.0,
            };
        }
        "archipelago" => {
            p.layout = Layout::Growth;
            p.m = 8;
            p.proximity = Proximity::Near;
            p.delta = 0.4;
            p.exit_doors = 2;
            p.topology.profile = TopologyProfile::RedundantExit;
            p.growth.islands = 2;
            p.growth.reach = 1.4;
            p.weights = ByClass {
                rect: 0.3,
                disc: 0.3,
                oct: 0.2,
                l: 0.2,
                star: 0.0,
            };
        }
        "central-hub" => {
            p.m = 8;
            p.delta = 0.5;
            p.p_t = 0.45;
            p.p_x = 0.3;
            p.topology.profile = TopologyProfile::Hub;
            p.weights = ByClass {
                rect: 0.25,
                disc: 0.15,
                oct: 0.3,
                l: 0.1,
                star: 0.2,
            };
        }
        "labyrinth" => {
            p.m = 4;
            p.width = 34.0;
            p.max_bends = 6;
            p.p_w = 0.45;
            p.p_z = 0.9;
            p.delta = 0.25;
            p.leaves = (p.leaves * 2).max(4);
            p.growth.start = GrowthStart::North;
            p.weights = ByClass {
                rect: 0.5,
                disc: 0.0,
                oct: 0.15,
                l: 0.35,
                star: 0.0,
            };
        }
        _ => return None,
    }
    Some(p)
}
