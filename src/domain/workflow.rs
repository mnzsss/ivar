//! Workflow model policy: which provider and model each stage of a feature
//! runs on, and how the layers that declare it resolve into one choice.
//!
//! Pure. Reading `ivar.json` and `.ivar/local.json` is the store's job and
//! dispatching to a harness is the skill's; this module owns the shape of a
//! policy, what makes one valid, and the precedence between layers:
//!
//! - Each stage (`plan`, `implementation`, `code_review`) holds an ordered,
//!   non-empty list of [`ModelTarget`]s.
//! - Layers apply `override`, then `local`, then `hall`. The first layer that
//!   declares a stage supplies its whole list; an upper layer never edits the
//!   list below it, and a stage nobody declares is `inherit`, which leaves the
//!   skill's current behavior alone.
//! - `fallback_cooldown_seconds` resolves on its own, over the same layers,
//!   and is 300 when none declares it.

use std::collections::HashSet;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::domain::provider::Provider;

mod packet;

pub use packet::packet_stem;

/// The cooldown a failed candidate gets when no layer sets one.
pub const DEFAULT_COOLDOWN_SECONDS: u32 = 300;

/// The only provider that may run `codex-cli`.
const CODEX_CLI_PROVIDER: &str = "codex";

/// A stage of a feature that can run on its own model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// The author of `plan.md` and the task packets.
    Plan,
    /// The writer of each task.
    Implementation,
    /// The independent Standards and Spec reviewers.
    CodeReview,
}

impl Role {
    /// Every stage, in the order they run.
    pub const ALL: [Role; 3] = [Role::Plan, Role::Implementation, Role::CodeReview];

    /// The key this stage has in `workflow.models`.
    #[must_use]
    pub const fn key(self) -> &'static str {
        match self {
            Role::Plan => "plan",
            Role::Implementation => "implementation",
            Role::CodeReview => "code_review",
        }
    }
}

/// How a target is launched.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
pub enum Runner {
    /// Through the harness's own delegation. What an absent `runner` means.
    #[default]
    #[serde(rename = "harness")]
    Harness,
    /// Through the local `codex review`, outside the harness catalog.
    #[serde(rename = "codex-cli")]
    CodexCli,
}

impl Runner {
    /// The name this runner has in the policy files.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Runner::Harness => "harness",
            Runner::CodexCli => "codex-cli",
        }
    }
}

/// One candidate for a stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelTarget {
    /// The logical provider id: `claude-code`, `codex` or `opencode`.
    pub provider: String,
    /// The provider's native model id, kept intact.
    pub model: String,
    /// The reasoning effort to ask for, when the provider supports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// `harness` when absent. `codex-cli` is only valid for `codex` in `code_review`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<Runner>,
}

/// The ordered candidates each stage declares. A stage left out inherits.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkflowModels {
    /// The authors of `plan.md` and the task packets.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<Vec<ModelTarget>>,
    /// The writers of each task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub implementation: Option<Vec<ModelTarget>>,
    /// The independent Standards and Spec reviewers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_review: Option<Vec<ModelTarget>>,
}

impl WorkflowModels {
    fn stage(&self, role: Role) -> Option<&Vec<ModelTarget>> {
        match role {
            Role::Plan => self.plan.as_ref(),
            Role::Implementation => self.implementation.as_ref(),
            Role::CodeReview => self.code_review.as_ref(),
        }
    }

    fn is_empty(&self) -> bool {
        Role::ALL.iter().all(|role| self.stage(*role).is_none())
    }
}

/// One layer of workflow policy: `ivar.json`, `.ivar/local.json` or a run's override.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkflowPolicy {
    /// Seconds a failed candidate rests before it is tried again. 300 when no layer sets it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1))]
    pub fallback_cooldown_seconds: Option<u32>,
    /// The ordered candidates for each stage this layer declares.
    #[serde(default, skip_serializing_if = "WorkflowModels::is_empty")]
    pub models: WorkflowModels,
}

/// Why a policy is refused: where, and what is wrong there.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{path}: {reason}")]
pub struct PolicyError {
    /// The field, as a path into the `workflow` object.
    pub path: String,
    /// What is wrong with it.
    pub reason: String,
}

impl PolicyError {
    fn new(path: impl Into<String>, reason: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            reason: reason.into(),
        }
    }
}

impl WorkflowPolicy {
    /// Refuse a policy whose shape cannot work: a zero cooldown, an empty
    /// chain, a blank field, an unknown provider, a repeated candidate, or a
    /// `codex-cli` runner anywhere but `codex` in `code_review`.
    ///
    /// # Errors
    ///
    /// The first [`PolicyError`] found, in stage order.
    pub fn validate(&self) -> Result<(), PolicyError> {
        if self.fallback_cooldown_seconds == Some(0) {
            return Err(PolicyError::new(
                "fallback_cooldown_seconds",
                "must be a positive number of seconds",
            ));
        }
        for role in Role::ALL {
            if let Some(targets) = self.models.stage(role) {
                validate_stage(role, targets)?;
            }
        }
        Ok(())
    }

    /// Refuse a policy that names a provider this hall has not registered.
    ///
    /// # Errors
    ///
    /// The first [`PolicyError`] found, in stage order.
    pub fn check_registered(&self, registered: &[Provider]) -> Result<(), PolicyError> {
        for role in Role::ALL {
            for (index, target) in self.models.stage(role).into_iter().flatten().enumerate() {
                let known = target
                    .provider
                    .parse::<Provider>()
                    .is_ok_and(|provider| registered.contains(&provider));
                if !known {
                    return Err(PolicyError::new(
                        target_path(role, index, "provider"),
                        format!(
                            "`{}` is not registered in `providers.available`",
                            target.provider
                        ),
                    ));
                }
            }
        }
        Ok(())
    }
}

fn target_path(role: Role, index: usize, field: &str) -> String {
    format!("models.{}[{index}].{field}", role.key())
}

fn validate_stage(role: Role, targets: &[ModelTarget]) -> Result<(), PolicyError> {
    if targets.is_empty() {
        return Err(PolicyError::new(
            format!("models.{}", role.key()),
            "must list at least one target; omit the stage to inherit",
        ));
    }
    let mut seen: HashSet<(&str, &str, Runner)> = HashSet::new();
    for (index, target) in targets.iter().enumerate() {
        let blank = |value: &str| value.trim().is_empty();
        if blank(&target.provider) {
            return Err(PolicyError::new(
                target_path(role, index, "provider"),
                "must not be blank",
            ));
        }
        if target.provider.parse::<Provider>().is_err() {
            return Err(PolicyError::new(
                target_path(role, index, "provider"),
                format!("`{}` is not a provider id", target.provider),
            ));
        }
        if blank(&target.model) {
            return Err(PolicyError::new(
                target_path(role, index, "model"),
                "must not be blank",
            ));
        }
        if target.reasoning_effort.as_deref().is_some_and(blank) {
            return Err(PolicyError::new(
                target_path(role, index, "reasoning_effort"),
                "must not be blank; omit it to leave the effort alone",
            ));
        }
        let runner = target.runner.unwrap_or(Runner::Harness);
        if runner == Runner::CodexCli
            && (role != Role::CodeReview || target.provider != CODEX_CLI_PROVIDER)
        {
            return Err(PolicyError::new(
                target_path(role, index, "runner"),
                "`codex-cli` only runs `codex` targets in `code_review`",
            ));
        }
        if !seen.insert((&target.provider, &target.model, runner)) {
            return Err(PolicyError::new(
                format!("models.{}[{index}]", role.key()),
                "repeats an earlier target with the same provider, model and runner",
            ));
        }
    }
    Ok(())
}

/// Which layer supplied a stage's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// `ivar.json`.
    Hall,
    /// `.ivar/local.json`.
    Local,
    /// The run's own `--override-json`.
    Override,
    /// No layer declared the stage: the skill's current behavior.
    Inherit,
}

impl fmt::Display for Source {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Source::Hall => "hall",
            Source::Local => "local",
            Source::Override => "override",
            Source::Inherit => "inherit",
        })
    }
}

/// Which layer supplied the cooldown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CooldownSource {
    /// `ivar.json`.
    Hall,
    /// `.ivar/local.json`.
    Local,
    /// The run's own `--override-json`.
    Override,
    /// No layer set one: [`DEFAULT_COOLDOWN_SECONDS`].
    Default,
}

impl fmt::Display for CooldownSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CooldownSource::Hall => "hall",
            CooldownSource::Local => "local",
            CooldownSource::Override => "override",
            CooldownSource::Default => "default",
        })
    }
}

/// One stage after resolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedRole {
    /// The layer the list came from.
    pub source: Source,
    /// The ordered candidates; empty for [`Source::Inherit`].
    pub targets: Vec<ModelTarget>,
    /// Seconds a failed candidate rests.
    pub fallback_cooldown_seconds: u32,
}

/// Every stage after resolution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedRoles {
    /// The authors of `plan.md` and the task packets.
    pub plan: ResolvedRole,
    /// The writers of each task.
    pub implementation: ResolvedRole,
    /// The independent reviewers.
    pub code_review: ResolvedRole,
}

/// The policy a run works under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedWorkflow {
    /// Each stage's list and where it came from.
    pub roles: ResolvedRoles,
    /// The cooldown every stage shares.
    pub fallback_cooldown_seconds: u32,
    /// The layer that set the cooldown.
    pub fallback_cooldown_source: CooldownSource,
}

/// Resolve the layers into one policy: per stage, the first of `run`, `local`
/// and `hall` that declares it, else `inherit`.
///
/// # Errors
///
/// The [`PolicyError`] of the first layer whose shape is invalid.
pub fn resolve_workflow(
    hall: Option<&WorkflowPolicy>,
    local: Option<&WorkflowPolicy>,
    run: Option<&WorkflowPolicy>,
) -> Result<ResolvedWorkflow, PolicyError> {
    let layers = [
        (Source::Override, run),
        (Source::Local, local),
        (Source::Hall, hall),
    ];
    for (_, layer) in layers {
        if let Some(policy) = layer {
            policy.validate()?;
        }
    }
    let (cooldown_source, cooldown) = [
        (CooldownSource::Override, run),
        (CooldownSource::Local, local),
        (CooldownSource::Hall, hall),
    ]
    .into_iter()
    .find_map(|(source, layer)| {
        layer
            .and_then(|policy| policy.fallback_cooldown_seconds)
            .map(|seconds| (source, seconds))
    })
    .unwrap_or((CooldownSource::Default, DEFAULT_COOLDOWN_SECONDS));
    let resolve_role = |role: Role| {
        let (source, targets) = layers
            .iter()
            .find_map(|(source, layer)| {
                layer
                    .and_then(|policy| policy.models.stage(role))
                    .map(|targets| (*source, targets.clone()))
            })
            .unwrap_or((Source::Inherit, Vec::new()));
        ResolvedRole {
            source,
            targets,
            fallback_cooldown_seconds: cooldown,
        }
    };
    Ok(ResolvedWorkflow {
        roles: ResolvedRoles {
            plan: resolve_role(Role::Plan),
            implementation: resolve_role(Role::Implementation),
            code_review: resolve_role(Role::CodeReview),
        },
        fallback_cooldown_seconds: cooldown,
        fallback_cooldown_source: cooldown_source,
    })
}

#[cfg(test)]
#[path = "../../tests/unit/domain/workflow.rs"]
mod tests;
