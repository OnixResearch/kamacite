//! Bounded Molten world-commit interchange conformance.
//!
//! This module owns byte-level admission, pinned cohort checks, independent
//! adapter parity, and deterministic receipts. Molten retains world semantics,
//! runtime behavior, restore compatibility, and authority.

mod cohort;
mod model;
#[cfg(feature = "std")]
mod parity;
#[cfg(feature = "std")]
mod parse;
#[cfg(feature = "std")]
mod update;

#[cfg(all(test, feature = "std"))]
mod tests;

pub use cohort::{
    compute_world_commit_cohort_identity, source_identity, validate_world_commit_cohort,
};
pub use model::*;
#[cfg(feature = "std")]
pub use parity::{evaluate_world_commit_parity, project_world_commit_receipt_for_valence};
#[cfg(feature = "std")]
pub use parse::{
    admit_world_commit_packed, canonicalize_world_commit_text, parse_world_commit_value,
    validate_world_commit_value,
};
#[cfg(feature = "std")]
pub use update::plan_world_commit_cohort_update;
