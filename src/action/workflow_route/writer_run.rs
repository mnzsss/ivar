//! Which run may reserve a writer, asked before the routing state is taken and
//! again once it is held.

use crate::domain::feature::{RunReceipt, RunStatus};
use crate::domain::name::FeatureName;
use crate::domain::provider::T3ThreadId;
use crate::error::{Failure, FixAction};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::workflow_state::Writer;

use super::super::execute::{self, LiveRun};
use super::super::feature::rename;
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
fn judge_writer_run(
    receipt: Option<&RunReceipt>,
    writer: &Writer,
    caller: Option<&T3ThreadId>,
) -> Result<(), Failure> {
    let current = receipt
        .filter(|r| r.status.holds_lock())
        .map(|r| (r.id.to_string(), r));
    match current {
        Some((id, run)) if id == writer.run_id && run.status == RunStatus::Active => {
            execute::require_coordinating_thread(
                run,
                caller,
                "workflow.writer_run_coordinated_elsewhere",
            )
        }
        Some((id, RunReceipt { status, .. })) if id == writer.run_id => Err(Failure::blocked(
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
pub(super) fn hold_writer_run(
    layout: &Layout,
    writer: &Writer,
    caller: Option<&T3ThreadId>,
) -> Result<LiveRun, Failure> {
    let feature = FeatureName::new(writer.feature.as_str())
        .map_err(|e| request_error("`writer.feature` is not a feature name", e.to_string()))?;
    let live = execute::lock_live_run(layout, &feature)?;
    judge_writer_run(live.as_ref().map(|live| &live.receipt), writer, caller)?;
    let live = live.ok_or_else(|| request_error("no live run", writer.feature.clone()))?;
    judge_pinned_plan(&live.receipt, writer)?;
    Ok(live)
}

/// The plan the dispatcher prepared its packet under must be the run's plan.
///
/// The run id alone does not say: `execute accept-revision` keeps it while the
/// plan, and the packets with it, change. A coordinator that prepared a packet
/// before the revision and selects after it must not have its reservation
/// stamped with the revised plan, or recovery would later mark that packet
/// done under a plan it was never written for.
fn judge_pinned_plan(receipt: &RunReceipt, writer: &Writer) -> Result<(), Failure> {
    if receipt.plan_fingerprint == writer.plan_fingerprint {
        return Ok(());
    }
    Err(Failure::blocked(
        "workflow.writer_plan_changed",
        "the run's plan is not the one this packet was prepared under",
    )
    .expected(format!(
        "the plan fingerprint of the live run: {}",
        receipt.plan_fingerprint
    ))
    .actual(writer.plan_fingerprint.clone())
    .fix(FixAction::safe(
        "workflow.reprepare_packet",
        "Read the run's plan fingerprint again (`ivar feature execute status <feature> --json`), \
         prepare the packet under that plan, and select with that fingerprint.",
    )))
}

/// A rename of the feature that was started and not finished or rolled back.
fn judge_no_rename(layout: &Layout, feature: &FeatureName) -> Result<(), Failure> {
    if !rename::is_pending(layout, feature)? {
        return Ok(());
    }
    Err(Failure::blocked(
        "workflow.writer_rename_pending",
        "a rename of this feature was interrupted, so it takes no new writer",
    )
    .expected("a feature whose rename has finished or been rolled back")
    .actual(format!("`{feature}` has a `.renaming` marker"))
    .fix(FixAction::safe(
        "workflow.finish_rename",
        "Finish the interrupted rename by running `ivar feature rename` again with the same \
         arguments (it resumes, or rolls back when it cannot go on), then select again.",
    )))
}

/// The same question, asked again once the routing state is held.
///
/// `hold_writer_run` read the receipt before the state lock was taken, and a
/// rename takes only the state lock: it can move the feature, with its
/// execution directory, in between. Under the state lock a rename is either
/// finished (the feature is gone from this name, and the receipt with it) or
/// waiting for this reservation, which it then sees. A rename that crashed
/// midway leaves its marker and both names resolving to one directory, so while
/// a marker exists nothing is reserved under either name. The receipt must
/// still be the same run under the plan the dispatcher pinned, or the
/// reservation would sit under a name no run answers to, or under a plan the
/// packet was not prepared for.
pub(super) fn recheck_writer_run(
    layout: &Layout,
    writer: &Writer,
    caller: Option<&T3ThreadId>,
) -> Result<(), Failure> {
    let feature = FeatureName::new(writer.feature.as_str())
        .map_err(|e| request_error("`writer.feature` is not a feature name", e.to_string()))?;
    judge_no_rename(layout, &feature)?;
    let receipt = if fs::is_dir(&layout.execution_dir(&feature))? {
        RunReceipt::read(layout, &feature)?
    } else {
        None
    };
    judge_writer_run(receipt.as_ref(), writer, caller)?;
    match receipt {
        Some(r) => judge_pinned_plan(&r, writer),
        None => Err(request_error("no live run", writer.feature.clone())),
    }
}
