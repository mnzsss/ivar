//! Which run may reserve a writer, asked before the routing state is taken and
//! again once it is held.

use crate::domain::feature::{RunReceipt, RunStatus};
use crate::domain::name::FeatureName;
use crate::error::{Failure, FixAction};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::workflow_state::Writer;

use super::super::execute::{self, LiveRun};
use super::request_error;

/// Whether `receipt` is a run that may take a new writer reservation: the
/// feature's run, the one `writer.run_id` names, and an active one.
///
/// A coordinator that was replaced by `execute start --restart` still holds
/// its old run id, and the new coordinator has already reconciled the old
/// reservations: letting the old one reserve again would put two writers on
/// one packet. A run that is paused (`Blocked`) or whose plan changed
/// (`Diverged`) holds the feature's run lock but has no coordinator dispatching,
/// so a fallback chosen then would start work nobody is watching; only
/// `Active` takes new writers. A reservation the run already holds is not
/// touched by either check.
fn judge_writer_run(receipt: Option<&RunReceipt>, writer: &Writer) -> Result<(), Failure> {
    let current = receipt
        .filter(|r| r.status.holds_lock())
        .map(|r| (r.id.to_string(), r.status));
    match current {
        Some((id, RunStatus::Active)) if id == writer.run_id => Ok(()),
        Some((id, status)) if id == writer.run_id => Err(Failure::blocked(
            "workflow.writer_run_not_active",
            format!("the run is {status}, so it takes no new writer"),
        )
        .expected("an active run: a coordinator attached and dispatching")
        .actual(status.to_string())
        .fix(FixAction::safe(
            "workflow.resume_run_first",
            "Resume the run (`ivar feature execute start`, or `execute accept-revision` \
             after a diverged plan) before dispatching a writer.",
        ))),
        other => Err(Failure::blocked(
            "workflow.writer_run_superseded",
            "this run is not the feature's live execution run",
        )
        .expected(format!(
            "the live run of `{}`: {}",
            writer.feature,
            other.map_or("none".to_owned(), |(id, _)| id)
        ))
        .actual(writer.run_id.clone())
        .fix(FixAction::safe(
            "workflow.stop_superseded_coordinator",
            "Stop dispatching writers from this run: it was replaced or has ended. \
             The live run's coordinator owns the feature's packets.",
        ))),
    }
}

/// The feature's live run, locked, when it is the active run that asks for the
/// writer. The lock is held by the caller across the reservation, so the run
/// cannot be replaced between this check and the write to the state. The order
/// is always run lock, then state lock.
pub(super) fn hold_writer_run(layout: &Layout, writer: &Writer) -> Result<LiveRun, Failure> {
    let feature = FeatureName::new(writer.feature.as_str())
        .map_err(|e| request_error("`writer.feature` is not a feature name", e.to_string()))?;
    let live = execute::lock_live_run(layout, &feature)?;
    judge_writer_run(live.as_ref().map(|live| &live.receipt), writer)?;
    live.ok_or_else(|| request_error("no live run", writer.feature.clone()))
}

/// The same question, asked again once the routing state is held.
///
/// `hold_writer_run` read the receipt before the state lock was taken, and a
/// rename takes only the state lock: it can move the feature, with its
/// execution directory, in between. Under the state lock a rename is either
/// finished (the feature is gone from this name, and the receipt with it) or
/// waiting for this reservation, which it then sees. The receipt must still be
/// the same run under the same plan, or the reservation would sit under a name
/// no run answers to.
pub(super) fn recheck_writer_run(layout: &Layout, writer: &Writer) -> Result<(), Failure> {
    let feature = FeatureName::new(writer.feature.as_str())
        .map_err(|e| request_error("`writer.feature` is not a feature name", e.to_string()))?;
    let receipt = if fs::is_dir(&layout.execution_dir(&feature))? {
        RunReceipt::read(layout, &feature)?
    } else {
        None
    };
    judge_writer_run(receipt.as_ref(), writer)?;
    match receipt {
        Some(r) if r.plan_fingerprint == writer.plan_fingerprint => Ok(()),
        _ => Err(Failure::blocked(
            "workflow.writer_run_superseded",
            "the run's plan changed while the writer was being reserved",
        )
        .expected("the plan fingerprint the reservation was made under")
        .actual(writer.plan_fingerprint.clone())
        .fix(FixAction::safe(
            "workflow.reselect",
            "Select again under the run's current plan.",
        ))),
    }
}
