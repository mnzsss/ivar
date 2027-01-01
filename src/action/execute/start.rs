use std::collections::BTreeMap;
use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::action::context::inspect::save_task_snapshot;
use crate::action::plan::identity::{PlanIdentity, read_packets};
use crate::action::session::lookup;
use crate::action::{Ctx, discover_hall, linear};
use crate::domain::feature::{Feature, Gate, RunReceipt};
use crate::domain::name::FeatureName;
use crate::domain::plan_lint::context_entries;
use crate::domain::session::rfc3339_now;
use crate::error::{Failure, Outcome, Report, Warning, WriteHuman};
use crate::store::feature::run;
use crate::store::layout::Layout;

use super::snapshot;

#[derive(Debug, Clone)]
pub struct StartInput {
    pub feature: String,
    pub plan: Option<String>,
    pub resume: bool,
    pub restart: bool,
    pub mode: Option<String>,
    /// The session this command runs in (`$IVAR_SESSION_ID`); preferred over
    /// the feature's other live sessions when it is one of them.
    pub session: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StartOutcome {
    pub feature: FeatureName,
    pub receipt: RunReceipt,
    pub receipt_path: Utf8PathBuf,
}
impl WriteHuman for StartOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "Run {} is {} (mode {})",
            self.receipt.id, self.receipt.status, self.receipt.mode
        )
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one linear sequence under the run lock: resume, refuse, or start"
)]
pub fn start(ctx: &Ctx, input: StartInput) -> Outcome<StartOutcome> {
    if input.resume && input.restart {
        return Err(Failure::blocked(
            "execute.resume_restart_conflict",
            "--resume and --restart cannot be used together",
        ));
    }
    let mode = input
        .mode
        .as_deref()
        .map(crate::domain::feature::RunMode::parse)
        .transpose()?;
    let layout = discover_hall(ctx)?;
    let feature = FeatureName::new(input.feature)?;
    let plan = super::plan_path(ctx, &layout, &feature, input.plan.as_deref());
    super::import_legacy(&layout, &feature, plan.clone())?;
    let session = lookup::resolve_in_feature(&layout, &feature, input.session.as_deref())?;
    let state = session.state.ok_or_else(|| {
        Failure::blocked(
            "execute.session_state_missing",
            "feature session has no state record",
        )
    })?;
    let feature_record = Feature::read(&layout, &feature)?.ok_or_else(|| {
        Failure::blocked(
            "feature.missing",
            format!("feature `{feature}` does not exist"),
        )
    })?;
    crate::action::feature::ensure_unrestricted_session_allowed(&layout, &feature_record)?;
    // Before the run lock, which nothing should hold for a network call.
    let unchanged =
        linear::require_unchanged(ctx, &layout, &feature, Gate::Plan, "feature execute start")?;
    let now = rfc3339_now();
    let _run_lock = super::lock_run(&layout, &feature)?;
    let mut current = RunReceipt::read(&layout, &feature)?;
    if input.resume
        && let Some(mut receipt) = current.take()
    {
        super::require_coordinating_thread(
            &receipt,
            ctx.t3_thread(),
            "execute.run_coordinated_elsewhere",
        )?;
        let pinned_path = ctx.resolve(&receipt.plan_path);
        super::require_run_plan(
            &layout,
            &mut receipt,
            &pinned_path,
            (session.id.clone(), state.provider),
            None,
        )?;
        if input.plan.is_some() && plan != pinned_path {
            super::require_plan_approval(&layout, &feature, &PlanIdentity::require(&plan)?)?;
        }
        receipt.resume(
            session.id.clone(),
            state.provider,
            ctx.t3_thread().cloned(),
            now.clone(),
        )?;
        if let Some(mode) = mode {
            receipt.change_mode(mode, session.id, state.provider, now)?;
        }
        let notices = unchanged.record(&layout, &feature)?;
        receipt.write(&layout)?;
        return Ok(started(ctx, &layout, receipt, true, notices));
    }
    if !input.restart
        && let Some(receipt) = current.as_ref().filter(|receipt| receipt.holds_lock())
    {
        return Err(Failure::blocked(
            "execute.run_active",
            format!("run {} is {}", receipt.id, receipt.status),
        )
        .fix(super::finish_or_interrupt_fix(&feature)));
    }
    let identity = PlanIdentity::require(&plan)?;
    super::require_plan_approval(&layout, &feature, &identity)?;
    let worktrees = feature_record
        .promotions
        .keys()
        .map(|repo| {
            (
                repo.to_string(),
                layout.repo_worktree(repo, &feature_record.branch),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let baseline = snapshot::baseline(&worktrees)?;
    // Everything that can refuse is above: a refused start changes nothing.
    let notices = unchanged.record(&layout, &feature)?;
    if let Some(mut receipt) = current {
        if receipt.holds_lock() {
            receipt.interrupt(now.clone())?;
            receipt.write(&layout)?;
        }
        run::archive_current(&layout, &feature)?;
    }
    let receipt = RunReceipt::start(
        crate::domain::feature::RunId::new(uuid::Uuid::new_v4().to_string())?,
        feature,
        plan,
        identity.fingerprint,
        baseline,
        session.id,
        state.provider,
        ctx.t3_thread().cloned(),
        now,
    )
    .with_mode(mode.unwrap_or_default());
    receipt.write(&layout)?;
    Ok(started(ctx, &layout, receipt, false, notices))
}

/// `resuming` keeps what the snapshot of a packet already records: its agent
/// may have run, and overwriting would hide a change it never saw. A new run
/// (including `--restart`) saves every packet again.
fn started(
    ctx: &Ctx,
    layout: &Layout,
    receipt: RunReceipt,
    resuming: bool,
    mut warnings: Vec<Warning>,
) -> Report<StartOutcome> {
    warnings.extend(save_task_snapshots(ctx, layout, &receipt, resuming));
    Report::with_warnings(
        StartOutcome {
            receipt_path: run::current_path(layout, &receipt.feature),
            feature: receipt.feature.clone(),
            receipt,
        },
        warnings,
    )
}

/// Keep each packet's `agent:<feature>/<task>` snapshot, so `ivar context
/// check` can answer. Nothing here stops the run.
pub(super) fn save_task_snapshots(
    ctx: &Ctx,
    layout: &Layout,
    receipt: &RunReceipt,
    resuming: bool,
) -> Vec<Warning> {
    let feature = &receipt.feature;
    let failed =
        |subject: &str, what: String| Warning::new("execute.task_snapshot_failed", subject, what);
    let tasks = ctx.resolve(&receipt.plan_path).with_file_name("tasks");
    let packets = match read_packets(&tasks) {
        Ok(packets) => packets,
        Err(failure) => return vec![failed(feature.as_str(), failure.what)],
    };
    let mut warnings = Vec::new();
    for packet in packets {
        let task = packet.file.strip_suffix(".md").unwrap_or(&packet.file);
        let name = format!("agent:{feature}/{task}");
        let includes: Vec<String> = context_entries(&packet.text)
            .into_iter()
            .filter(|(kind, _, _)| kind == "include")
            .map(|(_, id, _)| id)
            .collect();
        match save_task_snapshot(ctx, layout, &name, &includes, resuming) {
            Ok(saved) => warnings.extend(
                saved
                    .iter()
                    .map(|w| failed(&name, format!("{} {}", w.subject, w.what))),
            ),
            Err(failure) => warnings.push(failed(&name, failure.what)),
        }
    }
    warnings
}

#[cfg(test)]
#[path = "../../../tests/unit/action/execute/start.rs"]
mod tests;
