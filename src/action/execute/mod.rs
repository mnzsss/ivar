//! Provider-neutral Run Receipt lifecycle actions.

use camino::{Utf8Path, Utf8PathBuf};

use crate::action::Ctx;
use crate::action::plan::identity::PlanIdentity;

use crate::action::feature::remote::hall_remote;
use crate::action::feature::remote::push::{SyncScope, sync_feature};
use crate::action::feature::remote::recode;
use crate::domain::feature::RunId;
use crate::domain::name::FeatureName;
use crate::domain::session::rfc3339_now;
use crate::error::{Failure, FixAction, Warning};
use crate::infra::fs;
use crate::store::feature::run;
use crate::store::layout::Layout;

pub mod accept_revision;
pub mod checkpoint;
pub mod finish;
pub mod interrupt;
pub mod pause;
mod snapshot;
pub mod start;
pub mod status;

use crate::action::session::lookup;
use crate::domain::feature::{CoordinatorReport, RunReceipt};
use crate::domain::name::SessionId;
use crate::domain::provider::{Provider, T3ThreadId};

pub(crate) fn resolve_coordinator(
    layout: &Layout,
    feature: &FeatureName,
    receipt: &RunReceipt,
) -> Result<(SessionId, Provider), Failure> {
    let coordinator = receipt
        .current_coordinator()
        .map(|coordinator| coordinator.session.as_str());
    match lookup::resolve_in_feature(layout, feature, coordinator) {
        Ok(session) => {
            if let Some(state) = session.state {
                Ok((session.id, state.provider))
            } else if let Some(coordinator) = receipt.current_coordinator() {
                Ok((coordinator.session.clone(), coordinator.provider))
            } else {
                Err(Failure::blocked(
                    "execute.session_state_missing",
                    "feature session has no state record",
                ))
            }
        }
        Err(failure) if failure.code == "session.not_found" => {
            if let Some(coordinator) = receipt.current_coordinator() {
                Ok((coordinator.session.clone(), coordinator.provider))
            } else {
                Err(failure)
            }
        }
        Err(failure) => Err(failure),
    }
}
pub(crate) fn plan_path(
    ctx: &Ctx,
    layout: &Layout,
    feature: &FeatureName,
    plan: Option<&str>,
) -> Utf8PathBuf {
    plan.map_or_else(
        || layout.plan_dir(feature).join("plan.md"),
        |plan| ctx.resolve(Utf8Path::new(plan)),
    )
}

pub(crate) fn lock_run(layout: &Layout, feature: &FeatureName) -> Result<fs::Lock, Failure> {
    fs::ensure_dir(&layout.execution_dir(feature))?;
    Ok(fs::lock_exclusive(
        &layout.run_receipt(feature).with_extension("json.lock"),
    )?)
}

/// The run lock when the feature's execution directory exists, `None` when it
/// does not. Unlike [`lock_run`] it never creates the directory, so a lookup
/// that races a completed rename cannot resurrect the old name's directory.
pub(crate) fn lock_existing_run(
    layout: &Layout,
    feature: &FeatureName,
) -> Result<Option<fs::Lock>, Failure> {
    match fs::lock_exclusive(&layout.run_receipt(feature).with_extension("json.lock")) {
        Ok(lock) => Ok(Some(lock)),
        Err(fs::Error::Write { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            Ok(None)
        }
        Err(error) => Err(error.into()),
    }
}

/// Push the feature once a checkpoint or a pause is on disk (R-WAVE-SYNC).
///
/// A hall whose branch has no upstream has no remote for the feature to
/// travel through: nothing to push and nothing to report, so the verb
/// behaves as it did before this sync existed. Any other refusal or failure
/// is one warning, and the receipt stays as written. `auto_push: false` in
/// `ivar.json` turns the push off inside `sync_feature`.
pub(super) fn sync_run(layout: &Layout, feature: &FeatureName) -> Vec<Warning> {
    match hall_remote(layout, &crate::git::System) {
        Err(failure) if failure.code == "feature.remote_absent" => return Vec::new(),
        Err(failure) => {
            return vec![Warning::new(
                "execute.sync_failed",
                feature.as_str(),
                failure.what,
            )];
        }
        Ok(_) => {}
    }
    recode(
        sync_feature(
            layout,
            &crate::git::System,
            feature,
            SyncScope::SnapshotAndBranches,
        ),
        "execute.sync_refused",
        "execute.sync_failed",
    )
}

pub(super) fn require_plan_approval(
    layout: &Layout,
    feature: &FeatureName,
    plan: &PlanIdentity,
) -> Result<(), Failure> {
    let effective = crate::action::plan::effective_plan_fingerprint(layout, feature)?;
    if effective.is_some_and(|approved| plan.matches(&approved)) {
        return Ok(());
    }
    Err(plan_not_approved(
        feature,
        "the supplied plan and task packets are not currently approved",
    ))
}

/// Check the receipt's pinned plan before doing more work in it. A new bundle
/// identity is recorded without advancing the run. Changes only to upstream
/// gates require reapproval, but leave the pinned plan identity intact.
pub(super) fn require_run_plan(
    layout: &Layout,
    receipt: &mut RunReceipt,
    path: &Utf8Path,
    coordinator: (SessionId, Provider),
    report: Option<&CoordinatorReport>,
) -> Result<(), Failure> {
    let plan = PlanIdentity::require(path)?;
    if plan.matches(&receipt.plan_fingerprint) {
        return require_plan_approval(layout, &receipt.feature, &plan);
    }
    if receipt.status != crate::domain::feature::RunStatus::Diverged {
        let (session_id, provider) = coordinator;
        receipt.diverge(
            plan.fingerprint,
            report.cloned(),
            session_id,
            provider,
            rfc3339_now(),
        )?;
        receipt.write(layout)?;
    }
    let feature = &receipt.feature;
    let approve = format!("ivar plan approve {feature} plan");
    let accept = format!("ivar feature execute accept-revision {feature}");
    Err(Failure::blocked(
        "execute.plan_diverged",
        "the plan or its task packets changed while this run was active",
    )
    .fix(
        FixAction::safe(
            "execute.accept_revision",
            format!("Approve the revised plan with `{approve}`, then accept it with `{accept}`."),
        )
        .command(approve),
    ))
}

/// The fix every "run has no receipt yet" refusal offers.
pub(crate) fn start_run_fix(feature: &FeatureName) -> FixAction {
    let command = format!("ivar feature execute start {feature}");
    FixAction::safe(
        "execute.start_run",
        format!("Start a run with `{command}`."),
    )
    .command(command)
}

pub(crate) fn run_missing(feature: &FeatureName) -> Failure {
    Failure::blocked("execute.run_missing", "no current run receipt exists")
        .fix(start_run_fix(feature))
}

pub(crate) fn plan_not_approved(feature: &FeatureName, what: &str) -> Failure {
    let command = format!("ivar plan approve {feature} plan");
    Failure::blocked("execute.plan_not_approved", what.to_owned()).fix(
        FixAction::safe(
            "execute.approve_plan",
            format!(
                "Run `ivar plan status {feature}`, reapprove any invalidated upstream gates, then approve the plan with `{command}`."
            ),
        )
        .command(command),
    )
}

/// Refuse, under `code`, a T3 thread other than the one driving the active run.
///
/// Call it before [`require_run_plan`], which can write `diverged`: a refused
/// thread changes nothing.
pub(crate) fn require_coordinating_thread(
    receipt: &RunReceipt,
    caller: Option<&T3ThreadId>,
    code: &'static str,
) -> Result<(), Failure> {
    let (Some(recorded), Some(caller)) = (receipt.coordinated_elsewhere(caller), caller) else {
        return Ok(());
    };
    let feature = &receipt.feature;
    Err(
        Failure::blocked(code, "another T3 Code thread coordinates this run")
            .expected(format!("the coordinating thread {recorded}"))
            .actual(format!("thread {caller}"))
            .fix(FixAction::unsafe_(
                "execute.continue_in_coordinator",
                format!(
                    "Continue in thread {recorded}. If it stopped and a person decided to \
                     continue in this one, run `ivar feature execute pause {feature} --summary \
                     \"<where it stopped>\"` and then `ivar feature execute start {feature} \
                     --resume`."
                ),
            )),
    )
}

/// Abandoning a run discards the coordinator's place in it, so a human decides.
pub(crate) fn finish_or_interrupt_fix(feature: &FeatureName) -> FixAction {
    let command = format!("ivar feature execute interrupt {feature}");
    FixAction::unsafe_(
        "execute.finish_or_interrupt",
        format!(
            "Finish the run with `ivar feature execute finish {feature}`, accept a revision with \
             `ivar feature execute accept-revision {feature}`, or abandon it with `{command}`."
        ),
    )
    .command(command)
}

/// Preserve legacy execution evidence before an action reads or changes receipts.
pub(crate) fn import_legacy(
    layout: &Layout,
    feature: &FeatureName,
    plan_path: Utf8PathBuf,
) -> Result<(), Failure> {
    let _ = run::import(
        layout,
        feature,
        plan_path,
        RunId::new(uuid::Uuid::new_v4().to_string())?,
        &rfc3339_now(),
    )?;
    Ok(())
}

/// A feature's run that has not ended, with the run lock that keeps it so.
pub(crate) struct LiveRun {
    pub(crate) receipt: RunReceipt,
    _lock: fs::Lock,
}

/// The feature's run that has not ended, read while holding the run lock
/// `start`, `pause` and `finish` take to replace the receipt. The lock is held
/// until the returned value is dropped, so no restart can slip in between this
/// lookup and what the caller does with the run's id.
///
/// A feature with no execution directory has no run, so there is nothing to
/// lock and the receipt is never read unlocked: a run that starts a moment
/// later has an id nobody holds yet. The lock never creates the directory: one
/// a rename just moved away stays gone ([`lock_existing_run`]).
pub(crate) fn lock_live_run(
    layout: &Layout,
    feature: &FeatureName,
) -> Result<Option<LiveRun>, Failure> {
    let Some(lock) = lock_existing_run(layout, feature)? else {
        return Ok(None);
    };
    Ok(RunReceipt::read(layout, feature)?
        .filter(|receipt| receipt.status.holds_lock())
        .map(|receipt| LiveRun {
            receipt,
            _lock: lock,
        }))
}
