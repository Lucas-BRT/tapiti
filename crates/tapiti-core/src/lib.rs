//! Core model and generation algorithms for Tapiti.
// `!(a < b)` is deliberate: a NaN must take the negated branch, which `a >= b` would not.
#![expect(
    clippy::neg_cmp_op_on_partial_ord,
    reason = "NaN must take the negated branch, which `a >= b` would not"
)]
#![expect(
    clippy::suboptimal_flops,
    clippy::imprecise_flops,
    reason = "cross-platform and WASM float determinism requires plain +, -, *, /, sqrt without FMA or libm hypot"
)]

pub mod campaign;
pub mod cancel;
pub mod clock;
pub mod constraints;
pub mod generate;
pub mod geom;
pub mod metrics;
pub mod par;
pub mod params;
pub mod progression;
pub(crate) mod rng;
pub(crate) mod spatial;
pub(crate) mod spectral;
pub mod stage;
pub(crate) mod topology;
pub mod validate;
