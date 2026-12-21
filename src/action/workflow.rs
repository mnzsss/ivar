//! `ivar workflow resolve` — the model policy each stage of a feature runs on.
//!
//! Reads the hall's `workflow`, the user's `.ivar/local.json` and an optional
//! per-run override, and reports each stage's list with the layer it came
//! from. Reading only: nothing here changes the hall.

use std::io;

use serde::Serialize;

use crate::domain::workflow::{
    PolicyError, ResolvedRole, ResolvedWorkflow, WorkflowPolicy, resolve_workflow,
};
use crate::error::{Failure, FixAction, Outcome, Report, WriteHuman};
use crate::store::local_overlay;

use super::{Ctx, discover_hall, read_manifest};

/// The `schema` a resolved policy carries, so a reader can tell the shape.
const RESOLVE_SCHEMA: &str = "ivar.workflow.resolve/1";

/// Input for `ivar workflow resolve`.
#[derive(Debug, Clone, Default)]
pub struct ResolveInput {
    /// A workflow policy for this run only, as JSON; the same shape as `ivar.json`'s `workflow`.
    pub override_json: Option<String>,
}

/// What `ivar workflow resolve` found.
#[derive(Debug, Clone, Serialize)]
pub struct ResolveOutcome {
    /// Names this document's shape.
    pub schema: &'static str,
    #[serde(flatten)]
    resolved: ResolvedWorkflow,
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
            "fallback cooldown: {}s",
            self.resolved.fallback_cooldown_seconds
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
            write!(
                w,
                " runner={}",
                serde_json::to_value(runner)
                    .ok()
                    .and_then(|value| value.as_str().map(str::to_owned))
                    .unwrap_or_default()
            )?;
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
            "a JSON object with optional `fallback_cooldown_seconds` and `models` (`plan`, `implementation`, `code_review`)",
        )
        .actual(e.to_string())
        .fix(FixAction::safe(
            "workflow.fix_override",
            "Pass a policy shaped like `ivar.json`'s `workflow`.",
        ))
    })
}

/// Resolve the hall's, the user's and this run's workflow policy.
pub fn resolve(ctx: &Ctx, input: &ResolveInput) -> Outcome<ResolveOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let local = local_overlay::read_workflow(&layout)?;
    let run = input
        .override_json
        .as_deref()
        .map(parse_override)
        .transpose()?;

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
    Ok(Report::new(ResolveOutcome {
        schema: RESOLVE_SCHEMA,
        resolved,
    }))
}

#[cfg(test)]
#[path = "../../tests/unit/action/workflow.rs"]
mod tests;
