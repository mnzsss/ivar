//! `ivar workflow resolve` — the model policy each stage of a feature runs on.
//!
//! Reads the hall's `workflow`, the user's `.ivar/local.json` and an optional
//! per-run override, and reports each stage's list with the layer it came
//! from. With `--feature`, an explicit override is also kept with the feature's
//! live run (see [`active_run`]); nothing else here changes the hall.

use std::io;

use serde::Serialize;

use crate::domain::feature::{RunId, RunReceipt};
use crate::domain::name::FeatureName;
use crate::domain::workflow::{
    PolicyError, ResolvedRole, ResolvedWorkflow, WorkflowPolicy, resolve_workflow,
};
use crate::error::{Failure, FixAction, Outcome, Report, WriteHuman};
use crate::infra::fs;
use crate::store::feature::workflow_override::RunOverride;
use crate::store::layout::Layout;
use crate::store::local_overlay;

use super::feature::rename;
use super::{Ctx, discover_hall, execute, read_manifest};

/// The `schema` a resolved policy carries, so a reader can tell the shape.
const RESOLVE_SCHEMA: &str = "ivar.workflow.resolve/1";

/// Input for `ivar workflow resolve`.
#[derive(Debug, Clone, Default)]
pub struct ResolveInput {
    /// A workflow policy for this run only, as JSON; the same shape as `ivar.json`'s `workflow`.
    pub override_json: Option<String>,
    /// The feature whose run the override belongs to. With it, an override is
    /// kept with the run and applied again when the run is resumed.
    pub feature: Option<String>,
}

/// What `ivar workflow resolve` found.
#[derive(Debug, Clone, Serialize)]
pub struct ResolveOutcome {
    /// Names this document's shape.
    pub schema: &'static str,
    #[serde(flatten)]
    resolved: ResolvedWorkflow,
    /// The run whose kept override applies, when one does.
    #[serde(skip_serializing_if = "Option::is_none")]
    override_run_id: Option<String>,
}

impl WriteHuman for ResolveOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let roles = &self.resolved.roles;
        for (name, role) in [
            ("plan", &roles.plan),
            ("implementation", &roles.implementation),
            ("code_review", &roles.code_review),
        ] {
            write_role(w, name, role)?;
        }
        writeln!(
            w,
            "fallback cooldown: {}s ({})",
            self.resolved.fallback_cooldown_seconds, self.resolved.fallback_cooldown_source
        )
    }
}

fn write_role(w: &mut impl io::Write, name: &str, role: &ResolvedRole) -> io::Result<()> {
    writeln!(w, "{name} ({})", role.source)?;
    for (index, target) in role.targets.iter().enumerate() {
        write!(w, "  {}. {}/{}", index + 1, target.provider, target.model)?;
        if let Some(effort) = &target.reasoning_effort {
            write!(w, " effort={effort}")?;
        }
        if let Some(runner) = target.runner {
            write!(w, " runner={}", runner.as_str())?;
        }
        writeln!(w)?;
    }
    Ok(())
}

fn invalid(layer: &str, error: &PolicyError) -> Failure {
    Failure::blocked(
        "workflow.invalid_policy",
        format!("the {layer} workflow policy cannot be used"),
    )
    .expected("stages that list at least one distinct target of a registered provider")
    .actual(format!("`{}`: {}", error.path, error.reason))
    .fix(FixAction::safe(
        "workflow.fix_policy",
        format!("Correct the {layer} workflow policy, or leave the stage out to inherit."),
    ))
}

fn parse_override(raw: &str) -> Result<WorkflowPolicy, Failure> {
    serde_json::from_str(raw).map_err(|e| {
        Failure::blocked(
            "workflow.invalid_override",
            "`--override-json` is not a workflow policy",
        )
        .expected(
            "a JSON object with optional `fallback_cooldown_seconds` and `models` \
             (`plan`, `implementation`, `code_review`)",
        )
        .actual(e.to_string())
        .fix(FixAction::safe(
            "workflow.fix_override",
            "Pass a policy shaped like `ivar.json`'s `workflow`.",
        ))
    })
}

/// A feature's live run, with the lock that keeps it the live run.
struct ActiveRun {
    feature: FeatureName,
    run: RunId,
    _live: execute::LiveRun,
}

/// The feature's run that has not ended, when a feature is named, and the
/// run lock that keeps it that run.
///
/// The lock is the one `execute start`, `pause` and `finish` take to replace
/// the receipt ([`execute::lock_live_run`]). Holding it from the lookup to the
/// end of the override read and write keeps a concurrent restart from slipping
/// a new run in between, so the override on disk is always keyed to the run
/// current when it was written. The receipt is never read without the lock; a
/// feature with no execution directory has no run, and its override is used
/// once and not kept. A run that has not ended is enough, whether it is active,
/// paused (`blocked`) or `diverged`. A rename takes the routing state rather
/// than this lock, so the write also takes the routing state, after this lock,
/// and checks again that the name still has the run ([`confirm_override_target`]).
fn active_run(layout: &Layout, feature: Option<&str>) -> Result<Option<ActiveRun>, Failure> {
    let Some(raw) = feature else {
        return Ok(None);
    };
    let name = FeatureName::new(raw).map_err(|e| {
        Failure::blocked(
            "workflow.invalid_request",
            "`--feature` is not a feature name",
        )
        .expected("a feature name, as `ivar feature list` shows it")
        .actual(e.to_string())
        .fix(FixAction::safe(
            "workflow.fix_request",
            "Pass the feature the run executes.",
        ))
    })?;
    Ok(
        execute::lock_live_run(layout, &name)?.map(|live| ActiveRun {
            feature: name,
            run: live.receipt.id.clone(),
            _live: live,
        }),
    )
}

/// Under the routing-state lock, that the override is still being written for
/// the run it was read for, under a name that still resolves to it.
///
/// A feature rename holds the routing state and not the run lock. By the time
/// this runs the rename has either finished (the feature is gone from this
/// name, and writing would recreate the old execution directory with an
/// override nothing reads), or it is interrupted and its marker is there, or it
/// is waiting for this write and moves the override with the directory.
fn confirm_override_target(layout: &Layout, active: &ActiveRun) -> Result<(), Failure> {
    if rename::is_pending(layout, &active.feature)? {
        return Err(Failure::blocked(
            "workflow.override_rename_pending",
            "a rename of this feature was interrupted, so its override is not kept",
        )
        .expected("a feature whose rename has finished or been rolled back")
        .actual(format!("`{}` has a `.renaming` marker", active.feature))
        .fix(FixAction::safe(
            "workflow.finish_rename",
            "Finish the interrupted rename by running `ivar feature rename` again with the \
             same arguments, then resolve again with the feature's current name.",
        )));
    }
    let current = if fs::is_dir(&layout.execution_dir(&active.feature))? {
        RunReceipt::read(layout, &active.feature)?
    } else {
        None
    };
    if current.is_some_and(|r| r.status.holds_lock() && r.id == active.run) {
        return Ok(());
    }
    Err(Failure::blocked(
        "workflow.override_run_superseded",
        "the feature no longer has this run under this name",
    )
    .expected(format!(
        "run {} of `{}`, the one the override was read for",
        active.run, active.feature
    ))
    .actual("the feature was renamed or its run ended")
    .fix(FixAction::safe(
        "workflow.resolve_again",
        "Resolve again with the feature's current name.",
    )))
}

/// Resolve the hall's, the user's and this run's workflow policy.
pub fn resolve(ctx: &Ctx, input: &ResolveInput) -> Outcome<ResolveOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let local = local_overlay::read_workflow(&layout)?;
    let explicit = input
        .override_json
        .as_deref()
        .map(parse_override)
        .transpose()?;
    let active = active_run(&layout, input.feature.as_deref())?;
    let kept = match (&explicit, &active) {
        (None, Some(active)) => RunOverride::read(&layout, &active.feature)?
            .filter(|kept| kept.run_id == active.run)
            .map(|kept| kept.policy),
        _ => None,
    };
    let run = explicit.clone().or(kept);

    // The hall's layer was checked against its providers when the manifest was
    // read; the others are checked here, under their own names.
    let registered = manifest.providers().available();
    for (layer, policy) in [("local", local.as_ref()), ("override", run.as_ref())] {
        if let Some(policy) = policy {
            policy
                .validate()
                .and_then(|()| policy.check_registered(registered))
                .map_err(|e| invalid(layer, &e))?;
        }
    }
    let resolved = resolve_workflow(manifest.workflow(), local.as_ref(), run.as_ref())
        .map_err(|e| invalid("workflow", &e))?;
    let mut override_run_id = None;
    if let (Some(policy), Some(active)) = (&run, &active) {
        if explicit.is_some() {
            // Run lock (held by `active`), then the routing state, the order
            // `workflow select` takes them in; a rename takes only the latter.
            let _routing = crate::store::workflow_state::hold(&layout)?;
            confirm_override_target(&layout, active)?;
            RunOverride::new(active.run.clone(), policy.clone()).write(&layout, &active.feature)?;
        }
        override_run_id = Some(active.run.to_string());
    }
    Ok(Report::new(ResolveOutcome {
        schema: RESOLVE_SCHEMA,
        resolved,
        override_run_id,
    }))
}

#[cfg(test)]
#[path = "../../tests/unit/action/workflow.rs"]
mod tests;
