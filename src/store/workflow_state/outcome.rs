//! What a cooldown covers and how an attempt ends.

use serde::{Deserialize, Serialize};

use crate::domain::workflow::Runner;

/// What a cooldown covers: a provider instance, or one model on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    /// The logical provider id.
    pub provider: String,
    /// The harness instance that serves it.
    pub instance: String,
    /// How it is launched. A T3 instance may share its id with the local
    /// `codex-cli` runner, and the two must not share a cooldown. A state
    /// written before this field belongs to the harness.
    #[serde(default)]
    pub runner: Runner,
    /// The model, for a cooldown narrower than the instance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// Whether a scope is the whole instance or one model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScopeKind {
    /// Every model of the instance.
    Instance,
    /// One model of the instance.
    Model,
}

/// How an attempt ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The work finished.
    Succeeded,
    /// The instance's quota is spent.
    InstanceRateLimited,
    /// The instance cannot serve anything now.
    InstanceUnavailable,
    /// The model, and only the model, cannot be served.
    ModelUnavailable,
    /// The task failed for a reason that is not the provider's.
    TaskFailed,
    /// The attempt was stopped.
    Cancelled,
}

impl Outcome {
    /// The name this outcome has on the command line and in the JSON answers.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::InstanceRateLimited => "instance_rate_limited",
            Self::InstanceUnavailable => "instance_unavailable",
            Self::ModelUnavailable => "model_unavailable",
            Self::TaskFailed => "task_failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// The scope this outcome cools down, when it does.
    #[must_use]
    pub const fn cooldown(self) -> Option<ScopeKind> {
        match self {
            Self::InstanceRateLimited | Self::InstanceUnavailable => Some(ScopeKind::Instance),
            Self::ModelUnavailable => Some(ScopeKind::Model),
            Self::Succeeded | Self::TaskFailed | Self::Cancelled => None,
        }
    }
}
