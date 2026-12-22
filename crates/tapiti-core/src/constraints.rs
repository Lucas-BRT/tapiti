//! Human-in-the-loop floor constraints: pinned rooms and forbidden zones (V8).

use crate::geom::{Bounded, Shape, region_shape_within, shape_within};
use crate::params::{ShapeClass, ValidationError};
use serde::{Deserialize, Serialize};

/// An axis-aligned world-space rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rect {
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
}

impl Rect {
    /// Converts the rectangle to a 4-vertex polygon shape for exact geometric clearance tests.
    #[must_use]
    pub fn as_poly(self) -> Shape {
        Shape::Poly {
            pts: vec![
                [self.x0, self.y0],
                [self.x1, self.y0],
                [self.x1, self.y1],
                [self.x0, self.y1],
            ],
        }
    }

    /// Whether both dimensions are finite and strictly positive.
    #[must_use]
    pub fn is_valid(self) -> bool {
        self.x0.is_finite()
            && self.y0.is_finite()
            && self.x1.is_finite()
            && self.y1.is_finite()
            && self.x1 > self.x0
            && self.y1 > self.y0
    }
}

/// Functional role of a room on a floor.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Entrance,
    Exit,
    Plain,
}

/// A user-fixed room injected before procedural placement.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PinnedRoom {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default = "default_pinned_class")]
    pub cls: ShapeClass,
    pub rect: Rect,
    /// Optional exact geometry captured from an existing room so pinning preserves its
    /// exact shape, size, and position verbatim instead of re-fitting inside `rect`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<Shape>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
}

impl PinnedRoom {
    /// Translates the pinned room's bounding box and exact shape (if present) by `(dx, dy)`.
    pub fn translate(&mut self, dx: f64, dy: f64) {
        self.rect.x0 += dx;
        self.rect.x1 += dx;
        self.rect.y0 += dy;
        self.rect.y1 += dy;
        if let Some(shape) = &mut self.shape {
            match shape {
                Shape::Disc { c, .. } => {
                    c[0] += dx;
                    c[1] += dy;
                }
                Shape::Poly { pts } => {
                    for p in pts {
                        p[0] += dx;
                        p[1] += dy;
                    }
                }
            }
        }
    }
}

const fn default_pinned_class() -> ShapeClass {
    ShapeClass::Rect
}

/// Optional human-in-the-loop geometric constraints applied during generation and verified by V8.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct FloorConstraints {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pinned_rooms: Vec<PinnedRoom>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbidden_zones: Vec<Rect>,
}

impl FloorConstraints {
    /// Maximum pinned rooms or forbidden zones accepted by [`Self::validate`].
    pub const MAX_ITEMS: usize = 64;

    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.pinned_rooms.is_empty() && self.forbidden_zones.is_empty()
    }

    /// Validates that every pinned room and forbidden zone has finite positive extents.
    ///
    /// # Errors
    ///
    /// Returns [`ValidationError`] if the constraint counts exceed [`Self::MAX_ITEMS`] or any
    /// rectangle is degenerate or non-finite.
    pub fn validate(&self) -> Result<(), ValidationError> {
        if self.pinned_rooms.len() > Self::MAX_ITEMS {
            return Err(ValidationError::CountOutOfRange {
                field: "constraints.pinnedRooms".into(),
                max: Self::MAX_ITEMS,
            });
        }
        if self.forbidden_zones.len() > Self::MAX_ITEMS {
            return Err(ValidationError::CountOutOfRange {
                field: "constraints.forbiddenZones".into(),
                max: Self::MAX_ITEMS,
            });
        }
        for (i, pinned) in self.pinned_rooms.iter().enumerate() {
            if !pinned.rect.is_valid() {
                return Err(ValidationError::InvalidConstraint {
                    field: format!("constraints.pinnedRooms[{i}]"),
                    detail: "rect must have finite coordinates with x1 > x0 and y1 > y0",
                });
            }
        }
        for (i, rect) in self.forbidden_zones.iter().enumerate() {
            if !rect.is_valid() {
                return Err(ValidationError::InvalidConstraint {
                    field: format!("constraints.forbiddenZones[{i}]"),
                    detail: "rect must have finite coordinates with x1 > x0 and y1 > y0",
                });
            }
        }
        Ok(())
    }

    /// Whether `shape` comes within `margin` of any forbidden zone.
    #[must_use]
    pub fn shape_hits_forbidden(&self, shape: &Shape, margin: f64) -> bool {
        self.forbidden_zones
            .iter()
            .any(|zone| shape_within(shape, &zone.as_poly(), margin))
    }

    /// Whether a corridor `region` comes within `margin` of any forbidden zone.
    #[must_use]
    pub fn region_hits_forbidden(&self, region: &[Bounded], margin: f64) -> bool {
        self.forbidden_zones.iter().any(|zone| {
            let poly = zone.as_poly();
            let bounds = crate::geom::shape_bounds(&poly);
            region_shape_within(region, &poly, bounds, margin)
        })
    }
}
