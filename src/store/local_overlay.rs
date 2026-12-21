//! `.ivar/local.json` — a user's own layer over the hall's context profiles.
//!
//! Optional and gitignored with the rest of `.ivar/`. It may define profiles
//! the hall does not and narrow the hall's, never widen them (see
//! [`crate::domain::context::profile`]), and it may pick its own default
//! profile. Unlike `ivar.json` it is not versioned for migration: it holds one
//! person's choices, and a `version` is only there to refuse a file a newer
//! `ivar` wrote.
//!
//! ```json
//! { "version": 1, "context": { "default_profile": "lean", "profiles": { "lean": { "skills": { "deny": ["big"] } } } } }
//! ```
//!
//! It also holds the one person's choice to capture model requests
//! (`context.capture`, ADR-0018), read by [`read_request_capture`]. The hall's
//! `ivar.json` has no such setting: captures hold real content.
//!
//! ```json
//! { "context": { "capture": { "enabled": true, "codex_upstream": "chatgpt" } } }
//! ```
//!
//! And it holds one person's workflow model preferences (`workflow`), read by
//! [`read_workflow`]: the same shape as `ivar.json`'s, where a stage it
//! declares replaces the hall's list for that stage.
//!
//! ```json
//! { "workflow": { "models": { "implementation": [{ "provider": "codex", "model": "sol" }] } } }
//! ```

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::domain::context::profile::{Layer, ProfileDef};
use crate::domain::workflow::WorkflowPolicy;
use crate::error::{Failure, FixAction};
use crate::infra::json;
use crate::store::layout::Layout;

/// The version this build reads.
const VERSION: u32 = 1;

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Overlay {
    #[serde(default)]
    version: Option<u32>,
    #[serde(default)]
    context: Option<Context>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    workflow: Option<WorkflowPolicy>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Context {
    #[serde(default)]
    default_profile: Option<String>,
    #[serde(default)]
    profiles: BTreeMap<String, ProfileDef>,
    #[serde(default)]
    capture: Option<CaptureSetting>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CaptureSetting {
    #[serde(default)]
    enabled: bool,
    #[serde(default)]
    codex_upstream: CodexUpstream,
}

/// The Codex API that `codex_upstream` says the user's Codex talks to: their
/// own statement of their auth mode, which ivar does not check.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CodexUpstream {
    /// ChatGPT sign-in.
    #[default]
    Chatgpt,
    /// An OpenAI API key.
    Api,
}

impl<'de> Deserialize<'de> for CodexUpstream {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        match value.as_str() {
            "chatgpt" => Ok(Self::Chatgpt),
            "api" => Ok(Self::Api),
            _ => Err(serde::de::Error::custom(
                "`context.capture.codex_upstream` must be `chatgpt` or `api`",
            )),
        }
    }
}

/// What `.ivar/local.json` says about capturing model requests.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RequestCaptureSetting {
    pub enabled: bool,
    pub codex_upstream: CodexUpstream,
}

fn read_overlay(layout: &Layout) -> Result<Option<Overlay>, Failure> {
    let path = layout.local_overlay();
    let Some(raw) = json::read::<serde_json::Value>(&path)? else {
        return Ok(None);
    };
    let invalid = |reason: String| {
        Failure::blocked(
            "context.local_overlay_invalid",
            format!("`{path}` cannot be used: {reason}"),
        )
        .expected("a JSON object with `version` 1 and an optional `context` or `workflow`")
        .actual(reason)
        .fix(FixAction::safe(
            "context.fix_local_overlay",
            format!("Fix `{path}`, or delete it to use the hall's profiles as they are."),
        ))
    };
    let overlay: Overlay = serde_json::from_value(raw).map_err(|e| invalid(e.to_string()))?;
    if let Some(version) = overlay.version
        && version != VERSION
    {
        return Err(invalid(format!(
            "version {version}; this build reads version {VERSION}"
        )));
    }
    Ok(Some(overlay))
}

/// The local layer of context profiles. Absent file, empty layer.
///
/// # Errors
///
/// A blocked [`Failure`] when the file is not valid JSON, has a key this build
/// does not know, or was written by a newer `ivar`.
pub fn read(layout: &Layout) -> Result<Layer, Failure> {
    let context = read_overlay(layout)?
        .and_then(|overlay| overlay.context)
        .unwrap_or_default();
    Ok(Layer {
        profiles: context.profiles,
        default: context.default_profile,
    })
}

/// Whether, and against which Codex API, the user captures model requests.
/// Absent file or key: off, `chatgpt`.
///
/// # Errors
///
/// The same blocked [`Failure`] as [`read`], including an unknown key under
/// `context.capture` or a `codex_upstream` that is not `chatgpt` or `api`.
pub fn read_request_capture(layout: &Layout) -> Result<RequestCaptureSetting, Failure> {
    let capture = read_overlay(layout)?
        .and_then(|overlay| overlay.context)
        .and_then(|context| context.capture)
        .unwrap_or_default();
    Ok(RequestCaptureSetting {
        enabled: capture.enabled,
        codex_upstream: capture.codex_upstream,
    })
}

/// The user's own workflow model policy. Absent file or key: none.
///
/// # Errors
///
/// The same blocked [`Failure`] as [`read`], including a `workflow` key this
/// build does not know.
pub fn read_workflow(layout: &Layout) -> Result<Option<WorkflowPolicy>, Failure> {
    Ok(read_overlay(layout)?.and_then(|overlay| overlay.workflow))
}

#[cfg(test)]
#[path = "../../tests/unit/store/local_overlay.rs"]
mod tests;
