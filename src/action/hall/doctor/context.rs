//! The deterministic `context.*` findings: what ivar can say about the agent
//! context from sizes, hashes, references and config, never from meaning.
//!
//! Each finding carries numbers and ids, never content; its message states the
//! impact and its fix names a command to verify it when there is one. Budgets
//! are advisory, and no finding here changes a file.

use std::collections::{BTreeMap, BTreeSet};

use crate::action::Ctx;
use crate::action::context::capabilities::{self, ContextCapabilities};
use crate::action::context::inspect::{DoctorScan, doctor_home, scan_for_doctor};
use crate::action::context::tool_usage::UsageIndex;
use crate::domain::context::diagnosis::{self, Budget, Suppression};
use crate::domain::context::semantic;
use crate::domain::context::similarity;
use crate::domain::context::{
    ContextSource, Delivery, Entry, ObservabilityState, Part, SourceClass, Trust, counted_entries,
    scoped_entries,
};
use crate::domain::finding::{Evidence, EvidenceMethod, Finding, Severity};
use crate::domain::mcp::McpServerDef;
use crate::domain::name::HallName;
use crate::domain::provider::Provider;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::memory::db::{ReadOnlyOpen, open_current_read_only};
use crate::store::memory::observations;
use crate::store::memory::retention::{SESSION_RETENTION_DAYS, cutoff_before};
use crate::store::memory::telemetry;
use camino::Utf8Path;

/// The share of a provider's instruction limit from which a file is flagged
/// before it is truncated.
const NEAR_LIMIT_PERCENT: u64 = 80;

/// Minimum number of retained sessions with tool calls for `context.unused`.
const UNUSED_MIN_SESSIONS: u64 = 10;

/// Codes of the checks that generate files from `ivar.json`: when one of them
/// reports, a session reads context that does not match the hall.
const DRIFT_CODES: &[&str] = &[
    "instructions.managed_block_stale",
    "instructions.alias_regular",
    "instructions.alias_wrong_target",
    "instructions.alias_broken",
    "provider.skill_stale",
    "provider.skill_modified",
    "provider.command_stale",
    "provider.command_modified",
    "mcp.provider_config_stale",
];

/// What the context checks found and what they could not check.
pub(super) struct Evaluation {
    pub findings: Vec<Finding>,
    /// Whether the checks that need the inventory ran.
    pub inventory_ran: bool,
}

/// Run every context check. `existing` holds what the rest of `doctor` found,
/// from which the generated-file drift is read.
pub(super) fn evaluate(
    ctx: &Ctx,
    layout: &Layout,
    manifest: &Manifest,
    existing: &[Finding],
    now_epoch_secs: u64,
) -> Evaluation {
    let mut evaluation = evaluate_checks(ctx, layout, manifest, existing, now_epoch_secs);
    for finding in &mut evaluation.findings {
        if finding.code.starts_with("context.") && !is_policy(finding) {
            finding.suppressible = !NOT_SUPPRESSIBLE.contains(&finding.code);
        }
    }
    evaluation
}

include!("context_checks.rs");
include!("context_inventory.rs");
include!("context_near_duplicate.rs");
