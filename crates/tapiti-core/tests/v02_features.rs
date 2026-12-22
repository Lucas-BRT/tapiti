//! Integration tests for v0.2 core features: progression (V7), multi-floor campaigns, and constraints (V8).

use tapiti_core::campaign::{VerticalLinkMode, generate_campaign};
use tapiti_core::constraints::{PinnedRoom, Rect, Role};
use tapiti_core::params::{Layout, ShapeClass, Size, params_of_size, rich_of_size};
use tapiti_core::progression::RoomTag;
use tapiti_core::stage::stage;

#[test]
fn progression_layer_produces_solvable_deterministic_zones_and_locks() {
    let mut p = rich_of_size(Size::Medium);
    p.delta = 0.1; // ensure bridges exist for lock placement
    p.progression.enabled = true;
    p.progression.zones = 4;
    p.progression.max_locks = 2;
    assert!(p.validate().is_ok());

    let mut total_locks = 0usize;
    for seed in 1..=20u32 {
        let a = stage(seed, &p, 8);
        let b = stage(seed, &p, 8);
        assert!(a.violations.is_empty(), "seed {seed}: {:?}", a.violations);
        let prog_a = a.d.progression.as_ref().expect("progression present");
        let prog_b = b.d.progression.as_ref().expect("progression present");
        assert_eq!(prog_a, prog_b, "seed {seed}: deterministic progression");
        assert!(!prog_a.zones.is_empty(), "seed {seed}: zones missing");
        assert!(prog_a.room_tags.contains(&RoomTag::Entrance));
        assert!(prog_a.room_tags.contains(&RoomTag::Exit));
        total_locks += prog_a.locks.len();
    }
    assert!(
        total_locks > 0,
        "expected locks to be placed on low-delta floors"
    );
}

#[test]
fn campaign_generates_linked_multi_floor_stacks() {
    for mode in [
        VerticalLinkMode::StairPairs,
        VerticalLinkMode::ElevatorShafts,
    ] {
        let mut p = params_of_size(Size::Medium);
        p.campaign.floors = 3;
        p.campaign.link_mode = mode;
        p.progression.enabled = true;
        assert!(p.validate().is_ok());

        let c1 = generate_campaign(19, &p, 8);
        let c2 = generate_campaign(19, &p, 8);
        assert_eq!(c1.floors.len(), 3, "{mode:?}");
        assert_eq!(c1.links.len(), 2, "{mode:?}");
        assert!(
            c1.violations.is_empty(),
            "{mode:?} violations: {:?}",
            c1.violations
        );
        assert_eq!(c1.links, c2.links, "{mode:?} deterministic links");
    }
}

#[test]
fn constraints_preserve_pinned_rooms_and_keep_forbidden_zones_clear() {
    for layout in [Layout::Grid, Layout::Growth] {
        let mut p = params_of_size(Size::Medium);
        p.layout = layout;
        // Pin an entrance near top-left cell and forbid a region in the bottom-right corner.
        p.constraints.pinned_rooms.push(PinnedRoom {
            label: Some("Fixed Entry".into()),
            cls: ShapeClass::Rect,
            rect: Rect {
                x0: 56.0,
                y0: 56.0,
                x1: 214.0,
                y1: 174.0,
            },
            shape: None,
            role: Some(Role::Entrance),
        });
        p.constraints.forbidden_zones.push(Rect {
            x0: 1300.0,
            y0: 880.0,
            x1: 1620.0,
            y1: 1150.0,
        });
        assert!(p.validate().is_ok());

        let s = stage(5, &p, 8);
        assert!(
            s.violations.is_empty(),
            "{layout:?} violations: {:?}",
            s.violations
        );
        let entrance = s.d.entrance.expect("entrance exists");
        assert!(s.d.rooms[entrance].pinned, "{layout:?}: entrance is pinned");
    }
}

#[test]
fn pinning_existing_room_keeps_exact_shape_and_position_across_seeds() {
    let p = rich_of_size(Size::Small);
    let base = stage(1, &p, 8);
    let target = base
        .d
        .rooms
        .iter()
        .find(|r| r.alive && !r.leaf)
        .expect("at least one main room");

    let mut pinned_params = p.clone();
    pinned_params.constraints.pinned_rooms.push(PinnedRoom {
        label: None,
        cls: target.cls,
        rect: target.rect,
        shape: Some(target.shape.clone()),
        role: (target.role != Role::Plain).then_some(target.role),
    });

    // Re-generating the same seed with that room pinned must keep its exact shape & center.
    let same_seed = stage(1, &pinned_params, 8);
    let kept_same = same_seed
        .d
        .rooms
        .iter()
        .find(|r| r.pinned)
        .expect("pinned room present on same seed");
    assert_eq!(
        kept_same.shape, target.shape,
        "pinning an existing room must not mutate its shape on the same seed"
    );

    // Changing to a different seed must ALSO keep the pinned room's exact shape & position.
    let other_seed = stage(2, &pinned_params, 8);
    let kept_other = other_seed
        .d
        .rooms
        .iter()
        .find(|r| r.pinned)
        .expect("pinned room present on another seed");
    assert_eq!(
        kept_other.shape, kept_same.shape,
        "pinned room shape must remain invariant across different seeds"
    );

    // Even a rect-only PinnedRoom (shape: None) must stay invariant across seeds.
    let mut box_pin = p;
    box_pin.constraints.pinned_rooms.push(PinnedRoom {
        label: None,
        cls: ShapeClass::Disc,
        rect: target.rect,
        shape: None,
        role: None,
    });
    let b1 = stage(1, &box_pin, 8);
    let b2 = stage(9, &box_pin, 8);
    let r1 = b1.d.rooms.iter().find(|r| r.pinned).expect("b1 pinned");
    let r2 = b2.d.rooms.iter().find(|r| r.pinned).expect("b2 pinned");
    assert_eq!(
        r1.shape, r2.shape,
        "rect-only pin must not morph across seeds"
    );
}
