//! The Tapiti model's generator (`docs/model.md` §7): valid by construction.
//!
//! Every step only makes choices that keep the constraints already fixed, so nothing is drawn
//! and then thrown away whole. Deterministic: the same seed and Λ give the same stage.

use crate::cancel::Cancel;
use crate::geom::{
    Bounded, Bounds, Shape, TOUCH, V, add, area_of, band, bounded, centroid, corridor_region,
    cross, dir_of, dist, dot, joint, len, mul, polyline_length, region_shape_within, region_within,
    seg_dir, segs_cross, shape_bounds, shape_within, signed_area2, sub, trim_ends, turn_of,
};
use crate::par::{pflat_min, pmap_min};
use crate::params::{CLASSES, GrowthStart, Layout, Params, Proximity, ShapeClass, TopologyProfile};
use crate::rng::{Const, Mulberry, Rand};
use crate::spatial::SpatialHash;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::f64::consts::PI;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(feature = "diagnostic-profile")]
use std::time::{Duration, Instant};

mod beta;
mod candidates;
mod corridors;
mod cycles;
mod doors;
mod graph;
mod growth;
mod leaves;
mod pipeline;
mod roles;
mod rooms;
mod scaffold;
mod shapes;
mod state;
mod tree;
mod types;

use beta::{beta_now, measure_beta_max};
pub use candidates::candidates_for;
use candidates::{
    Action, Axes, Block, Changes, Opt, SegRef, box_gap_raw, candidates_for_indexed, mix_of,
    regions_may_be_within,
};
pub use corridors::outside_region;
use corridors::{for_each_route, region_of};
use cycles::add_cycles;
use doors::{exit_band, ports_of, slide};
pub use graph::room_hops;
use growth::grow_rooms;
use leaves::add_leaf_chambers;
use pipeline::report_progress;
pub use pipeline::{generate, generate_cancellable, generate_with_progress};
use roles::{assign_entrance_and_exit, path_rooms};
use rooms::build_rooms;
use scaffold::{Scaffold, build_scaffold};
use shapes::{Bx, fit};
use state::Gen;
use tree::span_tree;
pub use types::{
    Candidate, CandidateView, Edge, Floor, GenerationEvent, Node, Port, Rect, Role, Room, RouteType,
};
