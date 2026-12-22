//! The parameter vector Λ of the Tapiti model (§8).
//!
//! One generator, one Λ that a size preset or the user fills in. The JSON field names are
//! camelCase so a Λ copied from one frontend (desktop or web) loads in the other.

use crate::campaign::CampaignSpec;
use crate::constraints::FloorConstraints;
use crate::progression::ProgressionSpec;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use thiserror::Error;

/// Error returned by [`Params::validate`] when a parameter falls outside its supported bounds.
#[derive(Clone, Debug, PartialEq, Error)]
pub enum ValidationError {
    #[error("{field} must be between {min} and {max}.")]
    FloatOutOfRange { field: String, min: f64, max: f64 },
    #[error("{field} must be between {min} and {max}.")]
    IntOutOfRange { field: String, min: i32, max: i32 },
    #[error("{field} must be between 0 and {max}.")]
    CountOutOfRange { field: String, max: usize },
    #[error("{field} must be an integer.")]
    NotAnInteger { field: String },
    #[error("{field} must be {allowed}.")]
    InvalidChoice {
        field: &'static str,
        allowed: &'static str,
    },
    #[error("{field}: {detail}.")]
    InvalidConstraint { field: String, detail: &'static str },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShapeClass {
    #[serde(rename = "rect")]
    Rect,
    #[serde(rename = "disc")]
    Disc,
    #[serde(rename = "oct")]
    Oct,
    L,
    #[serde(rename = "star")]
    Star,
}

pub const CLASSES: [ShapeClass; 5] = [
    ShapeClass::Rect,
    ShapeClass::Disc,
    ShapeClass::Oct,
    ShapeClass::L,
    ShapeClass::Star,
];

impl ShapeClass {
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Rect => 0,
            Self::Disc => 1,
            Self::Oct => 2,
            Self::L => 3,
            Self::Star => 4,
        }
    }
    #[must_use]
    pub const fn name(self) -> &'static str {
        ["rect", "disc", "oct", "L", "star"][self.index()]
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct ByClass {
    pub rect: f64,
    pub disc: f64,
    pub oct: f64,
    #[serde(rename = "L")]
    pub l: f64,
    pub star: f64,
}

impl ByClass {
    #[must_use]
    pub const fn get(&self, c: ShapeClass) -> f64 {
        [self.rect, self.disc, self.oct, self.l, self.star][c.index()]
    }
    const fn new(rect: f64, disc: f64, oct: f64, l: f64, star: f64) -> Self {
        Self {
            rect,
            disc,
            oct,
            l,
            star,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Proximity {
    Rng,
    Gabriel,
    Delaunay,
    Near,
}

const fn yes() -> bool {
    true
}

/// How the rooms are laid out: one per grid block, or grown one from another off a parent's door.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Layout {
    #[default]
    Grid,
    Growth,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TopologyProfile {
    #[default]
    Classic,
    Backbone,
    Hub,
    RedundantExit,
    LongLoop,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct TopologySpec {
    pub profile: TopologyProfile,
    pub min_branches: usize,
    pub min_branch_depth: usize,
    pub min_exit_routes: usize,
    pub min_cycle_length: usize,
    pub min_hub_degree: usize,
}

impl Default for TopologySpec {
    fn default() -> Self {
        Self {
            profile: TopologyProfile::Classic,
            min_branches: 0,
            min_branch_depth: 0,
            min_exit_routes: 1,
            min_cycle_length: 0,
            min_hub_degree: 0,
        }
    }
}

impl TopologySpec {
    /// The requirements of the profile and the explicit minimums.
    ///
    /// Side branches and independent routes are measured from the path between the entrance
    /// and the exit, so without both they cannot hold and are left out.
    #[must_use]
    pub const fn requirements_with(self, anchors: bool) -> Self {
        let mut out = self.requirements();
        if !anchors {
            out.min_branches = 0;
            out.min_branch_depth = 0;
            out.min_exit_routes = 1;
        }
        out
    }

    #[must_use]
    pub const fn requirements(self) -> Self {
        let mut out = self;
        if out.min_branch_depth > 0 && out.min_branches < 1 {
            out.min_branches = 1;
        }
        match self.profile {
            TopologyProfile::Classic => {}
            TopologyProfile::Backbone => {
                if out.min_branches < 2 {
                    out.min_branches = 2;
                }
                if out.min_branch_depth < 1 {
                    out.min_branch_depth = 1;
                }
            }
            TopologyProfile::Hub => {
                if out.min_hub_degree < 3 {
                    out.min_hub_degree = 3;
                }
            }
            TopologyProfile::RedundantExit => {
                if out.min_exit_routes < 2 {
                    out.min_exit_routes = 2;
                }
            }
            TopologyProfile::LongLoop => {
                if out.min_cycle_length < 4 {
                    out.min_cycle_length = 4;
                }
            }
        }
        out
    }
}

/// Where the first room of the grown layout stands: the middle of the world, or against one of its borders (north is the top of the map).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum GrowthStart {
    #[default]
    Center,
    North,
    South,
    East,
    West,
}

/// Grown layout: rooms are placed one after another off a parent's door, instead of one per grid block.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GrowthSpec {
    /// Where the first room (the entrance, when there is one) stands.
    pub start: GrowthStart,
    /// Rooms to grow; 0 takes the number of live blocks the grid scaffold would have given.
    pub rooms: i32,
    /// Each room spawns 1..=branch children.
    pub branch: i32,
    /// Deepest generation a room may be in (the first room is 0).
    pub depth: i32,
    /// Placement bias: weight e^(cluster·n) with n the rooms near the spot. > 0 clumps, < 0 spreads out.
    pub cluster: f64,
    /// Mean corridor reach beyond the minimum, in cells.
    pub reach: f64,
    /// Clumps to split the rooms into; a bridge corridor three to six cells long starts each one after the first.
    pub islands: i32,
}

impl Default for GrowthSpec {
    fn default() -> Self {
        Self {
            start: GrowthStart::Center,
            rooms: 0,
            branch: 3,
            depth: 8,
            cluster: 0.0,
            reach: 1.0,
            islands: 1,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Params {
    /// The layout mode; the `growth` settings apply only to `growth`.
    #[serde(default)]
    pub layout: Layout,
    // Scaffold (§7.1)
    pub cols: i32,
    pub rows: i32,
    pub cell_w: f64,
    pub cell_h: f64,
    pub gap: f64,
    pub big: i32,
    pub drop: f64,
    /// Fractional displacement of interior grid lines; 0 preserves a uniform grid.
    #[serde(default)]
    pub layout_jitter: f64,
    /// Rotate polygonal rooms by a direction from the active direction alphabet.
    #[serde(default)]
    pub rotate_rooms: bool,
    // Shape classes (§7.2)
    pub weights: ByClass,
    pub max_of: ByClass,
    pub star_cells: i32,
    pub homophily: f64,
    // Directions (§1, §3.1)
    pub m: i32,
    pub disc_ports: i32,
    pub port_step: f64,
    // Corridors (§4)
    pub width: f64,
    pub clear: f64,
    pub exit: f64,
    pub seg: f64,
    pub min_len: f64,
    pub max_bends: i32,
    pub p_i: f64,
    pub p_l: f64,
    pub p_z: f64,
    #[serde(default)]
    pub p_w: f64,
    pub p_t: f64,
    pub p_x: f64,
    pub cost_bend: f64,
    pub cost_len: f64,
    pub cost45: f64,
    pub cost_facing: f64,
    /// The mixing matrix M (§7.3.1), keys `a-b` in CLASSES order; 0 forbids, missing is 1.
    pub mix: BTreeMap<String, f64>,
    // Candidate pairs (§7.3), density (§6.1), roles (V5)
    pub proximity: Proximity,
    pub near: f64,
    pub delta: f64,
    /// Whether the floor has an entrance room.
    #[serde(default = "yes")]
    pub entrance: bool,
    /// Whether the floor has an exit room (only with an entrance).
    #[serde(default = "yes")]
    pub exit_room: bool,
    pub exit_doors: i32,
    pub exit_min_hops: i32,
    // Leaf chambers (§7.6)
    pub leaves: i32,
    pub leaf_classes: ByClass,
    /// Junction conductance `ω_h` (§5.3): `None` merges the arms (`ω_h = ∞`), `Some(0.0)` disables T/X junctions, and finite `w > 0` scales junction weights by `w / (1 + w)` and attenuates junction coupling in `λ₂`.
    pub junction: Option<f64>,
    #[serde(default)]
    pub topology: TopologySpec,
    #[serde(default)]
    pub growth: GrowthSpec,
    /// Optional progression layer (zones, semantic room tags, lock-and-key).
    #[serde(default)]
    pub progression: ProgressionSpec,
    /// Optional multi-floor campaign configuration (`floors == 1` is a single floor).
    #[serde(default)]
    pub campaign: CampaignSpec,
    /// Optional human-in-the-loop geometric constraints (pinned rooms and forbidden zones).
    #[serde(default)]
    pub constraints: FloorConstraints,
}

/// The pair key of the mixing matrix, the same whatever the order.
#[must_use]
pub fn mix_key(a: ShapeClass, b: ShapeClass) -> String {
    let (x, y) = if a.index() <= b.index() {
        (a, b)
    } else {
        (b, a)
    };
    format!("{}-{}", x.name(), y.name())
}

fn full_mix() -> BTreeMap<String, f64> {
    let mut out = BTreeMap::new();
    for a in CLASSES {
        for b in CLASSES {
            out.insert(mix_key(a, b), 1.0);
        }
    }
    out
}

fn base() -> Params {
    Params {
        layout: Layout::Grid,
        cols: 4,
        rows: 3,
        cell_w: 270.0,
        cell_h: 230.0,
        gap: 56.0,
        big: 2,
        drop: 0.15,
        layout_jitter: 0.0,
        rotate_rooms: false,
        weights: ByClass::new(1.0, 0.0, 0.0, 0.0, 0.0),
        max_of: ByClass::new(10000.0, 10000.0, 10000.0, 10000.0, 10000.0),
        star_cells: 2,
        homophily: 0.0,
        m: 4,
        disc_ports: 8,
        port_step: 12.0,
        width: 44.0,
        clear: 12.0,
        exit: 24.0,
        seg: 24.0,
        min_len: 112.0,
        max_bends: 2,
        p_i: 1.0,
        p_l: 1.0,
        p_z: 0.6,
        p_w: 0.0,
        p_t: 0.0,
        p_x: 0.0,
        cost_bend: 1.0,
        cost_len: 0.004,
        cost45: 0.5,
        cost_facing: 0.5,
        mix: full_mix(),
        proximity: Proximity::Rng,
        near: 520.0,
        delta: 0.15,
        entrance: true,
        exit_room: true,
        exit_doors: 1,
        exit_min_hops: 3,
        leaves: 0,
        leaf_classes: ByClass::new(1.0, 0.0, 0.0, 0.0, 0.0),
        junction: None,
        topology: TopologySpec::default(),
        growth: GrowthSpec::default(),
        progression: ProgressionSpec::default(),
        campaign: CampaignSpec::default(),
        constraints: FloorConstraints::default(),
    }
}

fn check_float(field: &str, value: f64, min: f64, max: f64) -> Result<(), ValidationError> {
    if value.is_finite() && (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(ValidationError::FloatOutOfRange {
            field: field.to_owned(),
            min,
            max,
        })
    }
}

fn check_int(field: &str, value: i32, min: i32, max: i32) -> Result<(), ValidationError> {
    if (min..=max).contains(&value) {
        Ok(())
    } else {
        Err(ValidationError::IntOutOfRange {
            field: field.to_owned(),
            min,
            max,
        })
    }
}

fn check_count(field: &str, value: usize, max: usize) -> Result<(), ValidationError> {
    if value <= max {
        Ok(())
    } else {
        Err(ValidationError::CountOutOfRange {
            field: field.to_owned(),
            max,
        })
    }
}

fn check_by_class(name: &str, values: ByClass, min: f64, max: f64) -> Result<(), ValidationError> {
    for (class, value) in [
        ("rect", values.rect),
        ("disc", values.disc),
        ("oct", values.oct),
        ("L", values.l),
        ("star", values.star),
    ] {
        check_float(&format!("{name}.{class}"), value, min, max)?;
    }
    Ok(())
}

impl Params {
    /// Checks every parameter against its supported domain and finite numeric bounds.
    ///
    /// # Errors
    ///
    /// Returns a [`ValidationError`] identifying the first parameter that violates its domain.
    pub fn validate(&self) -> Result<(), ValidationError> {
        self.validate_grid_and_corridors()?;
        for (name, value) in [
            ("pI", self.p_i),
            ("pL", self.p_l),
            ("pZ", self.p_z),
            ("pW", self.p_w),
            ("pT", self.p_t),
            ("pX", self.p_x),
            ("costBend", self.cost_bend),
            ("costLen", self.cost_len),
            ("cost45", self.cost45),
            ("costFacing", self.cost_facing),
        ] {
            check_float(name, value, 0.0, 1000.0)?;
        }
        check_by_class("weights", self.weights, 0.0, 1000.0)?;
        check_by_class("maxOf", self.max_of, 0.0, 10000.0)?;
        for (class, value) in [
            ("rect", self.max_of.rect),
            ("disc", self.max_of.disc),
            ("oct", self.max_of.oct),
            ("L", self.max_of.l),
            ("star", self.max_of.star),
        ] {
            if value.fract() != 0.0 {
                return Err(ValidationError::NotAnInteger {
                    field: format!("maxOf.{class}"),
                });
            }
        }
        check_by_class("leafClasses", self.leaf_classes, 0.0, 1000.0)?;
        for (name, value) in &self.mix {
            check_float(&format!("mix.{name}"), *value, 0.0, 1.0)?;
        }
        if let Some(value) = self.junction {
            check_float("junction", value, 0.0, 10000.0)?;
        }
        check_int("exitDoors", self.exit_doors, 1, 1000)?;
        check_int("exitMinHops", self.exit_min_hops, 1, 1000)?;
        check_int("leaves", self.leaves, 0, 1000)?;
        check_count("topology.minBranches", self.topology.min_branches, 1000)?;
        check_count(
            "topology.minBranchDepth",
            self.topology.min_branch_depth,
            1000,
        )?;
        check_count(
            "topology.minExitRoutes",
            self.topology.min_exit_routes,
            1000,
        )?;
        check_count(
            "topology.minCycleLength",
            self.topology.min_cycle_length,
            1000,
        )?;
        check_count("topology.minHubDegree", self.topology.min_hub_degree, 1000)?;
        if !(1..=8).contains(&self.progression.zones) {
            return Err(ValidationError::CountOutOfRange {
                field: "progression.zones".into(),
                max: 8,
            });
        }
        check_count("progression.maxLocks", self.progression.max_locks, 6)?;
        if !(1..=16).contains(&self.campaign.floors) {
            return Err(ValidationError::CountOutOfRange {
                field: "campaign.floors".into(),
                max: 16,
            });
        }
        self.constraints.validate()?;
        Ok(())
    }

    fn validate_grid_and_corridors(&self) -> Result<(), ValidationError> {
        check_int("cols", self.cols, 1, 64)?;
        check_int("rows", self.rows, 1, 64)?;
        check_float("cellW", self.cell_w, 1.0, 5000.0)?;
        check_float("cellH", self.cell_h, 1.0, 5000.0)?;
        check_float("gap", self.gap, 0.0, 1000.0)?;
        check_int("big", self.big, 0, 1000)?;
        check_float("drop", self.drop, 0.0, 1.0)?;
        check_float("layoutJitter", self.layout_jitter, 0.0, 0.45)?;
        check_float("homophily", self.homophily, -1.0, 1.0)?;
        check_float("portStep", self.port_step, 0.1, 10000.0)?;
        check_float("width", self.width, 0.1, 10000.0)?;
        check_float("clear", self.clear, 0.0, 1000.0)?;
        check_float("exit", self.exit, 0.1, 10000.0)?;
        check_float("seg", self.seg, 0.1, 10000.0)?;
        check_float("minLen", self.min_len, 0.1, 10000.0)?;
        check_float("near", self.near, 0.1, 10000.0)?;
        check_float("delta", self.delta, 0.0, 1.0)?;
        if !matches!(self.m, 4 | 8) {
            return Err(ValidationError::InvalidChoice {
                field: "m",
                allowed: "4 or 8",
            });
        }
        if !matches!(self.disc_ports, 4 | 8 | 16) {
            return Err(ValidationError::InvalidChoice {
                field: "discPorts",
                allowed: "4, 8 or 16",
            });
        }
        if !matches!(self.max_bends, 0 | 1 | 2 | 4 | 5 | 6) {
            return Err(ValidationError::InvalidChoice {
                field: "maxBends",
                allowed: "0, 1, 2, 4, 5 or 6",
            });
        }
        check_int("growth.rooms", self.growth.rooms, 0, 2000)?;
        check_int("growth.branch", self.growth.branch, 1, 16)?;
        check_int("growth.depth", self.growth.depth, 1, 200)?;
        check_int("growth.islands", self.growth.islands, 1, 16)?;
        check_float("growth.cluster", self.growth.cluster, -10.0, 10.0)?;
        check_float("growth.reach", self.growth.reach, 0.0, 20.0)?;
        check_int("starCells", self.star_cells, 1, 1000)?;
        Ok(())
    }

    /// The topology requirements this Λ can meet.
    ///
    /// Requirements that need the path between an entrance and an exit are left out without
    /// both. Multi-island growth floors support independent routes to the exit via secondary
    /// inter-island bridges.
    #[must_use]
    pub const fn topology_requirements(&self) -> TopologySpec {
        self.topology
            .requirements_with(self.entrance && self.exit_room)
    }
}

/// A starting size for the floor: the grid, large blocks, and leaf chambers.
///
/// Every other parameter stays at its default and any value can be changed afterwards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    Small,
    Medium,
    Large,
    Huge,
}

impl Size {
    pub const ALL: [Self; 4] = [Self::Small, Self::Medium, Self::Large, Self::Huge];

    #[must_use]
    pub const fn name(self) -> &'static str {
        ["small", "medium", "large", "huge"][self as usize]
    }

    /// The size at position `n` (1 to 4) of `ALL`, clamped.
    #[must_use]
    pub const fn of_index(n: usize) -> Self {
        let clamped = if n < 1 {
            1
        } else if n > 4 {
            4
        } else {
            n
        };
        Self::ALL[clamped - 1]
    }

    /// Columns by rows of the grid.
    #[must_use]
    pub const fn grid(self) -> (i32, i32) {
        [(4, 3), (6, 5), (10, 8), (16, 12)][self as usize]
    }
}

/// Λ of a size: the grid, about one large block in seven cells, one leaf chamber in eight and the exit distance that fits.
#[must_use]
pub fn params_of_size(size: Size) -> Params {
    let mut p = base();
    let (cols, rows) = size.grid();
    let cells = cols * rows;
    p.cols = cols;
    p.rows = rows;
    p.big = (cells + 3) / 7;
    p.leaves = [1, 4, 10, 24][size as usize];
    // A small floor has few rooms between its two ends: the exit must be at least this many room hops from the entrance.
    p.exit_min_hops = [2, 3, 4, 5][size as usize];
    p
}

/// `params_of_size` with every shape, junction and connection option switched on.
///
/// Intended for tests, benchmarks and demos: a floor that uses the whole generator.
/// It is not a preset of the apps, which start from `params_of_size`.
#[must_use]
pub fn rich_of_size(size: Size) -> Params {
    let mut p = params_of_size(size);
    p.m = 8;
    p.weights = ByClass::new(0.3, 0.2, 0.15, 0.2, 0.15);
    p.proximity = Proximity::Near;
    p.delta = 0.55;
    p.p_t = 0.25;
    p.p_x = 0.15;
    p.exit_doors = 2;
    p.exit_min_hops = 4;
    p.leaf_classes = ByClass::new(1.0, 1.0, 1.0, 0.0, 0.0);
    p
}
