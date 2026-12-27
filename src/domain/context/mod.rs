//! A pure model of agent context: sources and their cost.
//!
//! `policy` is the class ivar must never cut. [`SourceClass::is_protected`] is
//! the one place that says so, and [`policy`] holds the explicit
//! `ivar:policy` block rules the guard and `ivar sync` enforce.

pub mod agent;
pub(crate) mod capture;
pub mod deferral;
pub mod diagnosis;
pub mod gateway;
pub(crate) mod instructions;
pub mod inventory;
pub mod measurement;
pub mod policy;
pub mod pricing;
pub mod profile;
pub mod proposal;
pub mod repo_total;
pub mod root_file;
pub mod selection;
pub mod semantic;
pub mod semantic_cache;
pub mod similarity;
pub mod snapshot;
pub mod source;
pub mod tool_filter;
pub mod usage;

pub use inventory::{ClassTotal, Entry, by_class, counted_entries, scoped_entries};
pub use measurement::{Part, TokenRange};
pub use repo_total::{RepoTotal, by_repo};
pub use snapshot::{Change, Diff, Record, diff};
pub use source::{
    ContextSource, Delivery, Freshness, HallRegion, Observability, ObservabilityState, Owner,
    Scope, SourceClass, SourceId, Trust, Usage, UsageValue, Verified, classify_hall, content_hash,
    counted, cuttable,
};

#[cfg(test)]
#[path = "../../../tests/unit/domain/context/mod.rs"]
mod tests;
