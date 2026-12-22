//! Versioned, self-contained JSON export of a generated floor, its metrics, and validation state.

use crate::RenderError;
use serde::Serialize;
use tapiti_core::generate::Floor;
use tapiti_core::metrics::Metrics;

/// Schema version tag emitted in [`FloorExportV1`].
pub const FLOOR_EXPORT_SCHEMA_VERSION: &str = "1.0";

/// Stable, self-describing JSON export envelope for game engines and external tools.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FloorExportV1<'a> {
    pub schema_version: &'static str,
    pub tapiti_version: &'static str,
    pub seed: u32,
    pub violations: &'a [String],
    pub metrics: &'a Metrics,
    pub floor: &'a Floor,
}

/// Serializes `floor`, `metrics`, and `violations` into a formatted [`FloorExportV1`] JSON document.
///
/// # Errors
///
/// Returns [`RenderError::Json`] if serialization fails.
pub fn floor_export_json(
    floor: &Floor,
    metrics: &Metrics,
    violations: &[String],
) -> Result<String, RenderError> {
    let payload = FloorExportV1 {
        schema_version: FLOOR_EXPORT_SCHEMA_VERSION,
        tapiti_version: env!("CARGO_PKG_VERSION"),
        seed: floor.seed,
        violations,
        metrics,
        floor,
    };
    Ok(serde_json::to_string_pretty(&payload)?)
}
