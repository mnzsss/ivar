//! `ivar memory capture`: turns one provider hook payload into a sanitized
//! Observation appended to the session's spool file. It opens the memory
//! database only to bind a dispatched subagent to its task (only at the
//! current schema, never migrating, waiting at most 250 ms for a lock), and
//! swallows every failure so an agent is never blocked by it.
//!
//! The one thing it does besides spooling: when a session that has no feature
//! ends, it starts `ivar hall sync` in a process of its own and returns without
//! waiting, so the pages that session wrote outside any feature reach the
//! hall's history even if nobody ever runs `ivar session stop`.

use camino::{Utf8Path, Utf8PathBuf};

use super::classify;
use super::hall_sync::{ivar_program, sync_hall_detached};
use super::mcp::same_hall;
use crate::action::session::env::SessionEnv;
use crate::domain::context::usage::{Harness, NativeSession};
use crate::domain::observation::{Importance, Observation, SourceEvent, event_id};
use crate::domain::provider::Provider;
use crate::domain::sanitize::{SanitizeContext, Sanitized};
use crate::domain::session::rfc3339_now;
use crate::infra::proc;
use crate::providers::capture::{CaptureEvent, CaptureKind, parse_capture};
use crate::store::layout::Layout;
use crate::store::memory::spool::{self, SpoolKey};

const MIN_REDACTED_ENV_VALUE_CHARS: usize = 6;

#[derive(Debug, Default, Clone)]
pub struct CaptureEnv {
    pub hall: Option<Utf8PathBuf>,
    pub session_id: Option<String>,
    pub provider: Option<String>,
    pub feature: Option<String>,
    pub session_path: Option<Utf8PathBuf>,
}

impl CaptureEnv {
    #[must_use]
    pub fn from_process() -> Self {
        let var = |name: &str| std::env::var(name).ok().filter(|value| !value.is_empty());
        Self {
            hall: var("IVAR_HALL").map(Utf8PathBuf::from),
            session_id: var("IVAR_SESSION_ID"),
            provider: var("IVAR_PROVIDER"),
            feature: var("IVAR_FEATURE"),
            session_path: var("IVAR_SESSION_PATH").map(Utf8PathBuf::from),
        }
    }
}

pub fn capture(provider: Provider, stdin: &str, env: &CaptureEnv) {
    let _ = try_capture(provider, stdin, env);
}

fn try_capture(provider: Provider, stdin: &str, env: &CaptureEnv) -> Option<()> {
    let event = parse_capture(provider, stdin).ok()?;
    // The tool's draft and response belong only to the local review store.
    if let CaptureKind::Tool { name, .. } = &event.kind
        && name.ends_with("memory_learning_review")
    {
        return Some(());
    }
    let layout = match &env.hall {
        Some(hall) => Layout::at(hall.clone()),
        None => Layout::discover(event.cwd.as_deref()?).ok()??,
    };
    let resolved;
    let env = if env.session_id.is_none() {
        resolved = resolve_by_cwd(env, event.cwd.as_deref(), &layout);
        &resolved
    } else {
        env
    };
    let observation = build_observation(provider, &event, env, &layout);
    let sanitized = Sanitized::sanitize(observation, &sanitize_context(&layout)).ok()?;
    let key = SpoolKey::new(env.session_id.as_deref(), &event.native_session_id);
    spool::append(&layout.memory_spool_dir(), &key, &sanitized).ok()?;
    bind_dispatched_agent(&event.kind, &layout);
    if wants_native_snapshot(&event.kind, env.session_id.as_deref()) {
        snapshot_detached(&layout, provider, &event.native_session_id);
    }
    if matches!(event.kind, CaptureKind::Ended { .. }) && env.feature.is_none() {
        sync_hall_detached(&layout);
    }
    Some(())
}

/// A finished subagent dispatch whose prompt opens with `agent:<feature>/<task>`
/// is bound to that task, so the attempt exists without the coordinator's help.
/// This is the one write to the database; it is rare, idempotent and best
/// effort, and it skips a database that is busy or needs a migration.
fn bind_dispatched_agent(kind: &CaptureKind, layout: &Layout) {
    if let CaptureKind::Tool {
        name,
        input,
        failed: false,
        result,
    } = kind
        && matches!(name.as_str(), "Agent" | "Task")
    {
        let _ = crate::action::context::bind::bind_dispatch(layout, input, result.as_deref());
    }
}

fn wants_native_snapshot(kind: &CaptureKind, session_id: Option<&str>) -> bool {
    matches!(kind, CaptureKind::Started) && session_id.is_none()
}

fn snapshot_detached(layout: &Layout, provider: Provider, id: &str) {
    let harness = match provider {
        Provider::ClaudeCode | Provider::T3 => Harness::ClaudeCode,
        Provider::Codex => Harness::Codex,
        _ => return,
    };
    // An id the child would refuse is not worth a process.
    let Some(native) = NativeSession::new(harness, id) else {
        return;
    };
    let Some(program) = ivar_program() else {
        return;
    };
    let command = proc::Command::new(program)
        .args(["context", "snapshot", "--native", &native.to_string()])
        .cwd(layout.root());
    let log = layout.context_snapshot_log();
    if let Some(parent) = log.parent() {
        let _ = crate::infra::fs::ensure_dir(parent);
    }
    let _ = proc::detach_to_log(&command, &log);
}

/// `env` with the session, feature, provider and view dir of the `ivar`
/// session whose view dir holds `cwd`, when it is a session of this hall. Any
/// failure leaves `env` as it was: no session.
fn resolve_by_cwd(env: &CaptureEnv, cwd: Option<&Utf8Path>, layout: &Layout) -> CaptureEnv {
    let mut resolved = env.clone();
    // Every view dir and worktree of a session lies under the hall: a cwd
    // outside it needs no manifest or filesystem walk.
    let found = cwd
        .filter(|cwd| within_hall(cwd, layout.root()))
        .and_then(|cwd| SessionEnv::resolve_for_agent(cwd, None).ok().flatten())
        .filter(|found| same_hall(&found.hall, layout.root()));
    if let Some(found) = found {
        resolved.session_id = Some(found.session_id);
        resolved.feature = resolved
            .feature
            .or_else(|| found.feature.map(|feature| feature.to_string()));
        resolved.provider = resolved
            .provider
            .or_else(|| Some(found.provider.id().to_owned()));
        resolved.session_path = resolved.session_path.or(Some(found.view_dir));
    }
    resolved
}

/// Whether `cwd` lies under the hall `root`, compared canonically so a
/// symlinked path still matches. An unresolvable path does not.
fn within_hall(cwd: &Utf8Path, root: &Utf8Path) -> bool {
    match (cwd.canonicalize_utf8(), root.canonicalize_utf8()) {
        (Ok(cwd), Ok(root)) => cwd.starts_with(root),
        _ => false,
    }
}

fn build_observation(
    provider: Provider,
    event: &CaptureEvent,
    env: &CaptureEnv,
    layout: &Layout,
) -> Observation {
    let (source_event, origin, importance, body) = match &event.kind {
        CaptureKind::Started => (
            SourceEvent::SessionStarted,
            None,
            Importance::session_started(),
            "{}".to_owned(),
        ),
        CaptureKind::Prompted { text } => {
            let origin = classify::prompt_origin(text);
            (
                SourceEvent::SessionPrompted,
                Some(origin),
                Importance::session_prompted(origin),
                text.clone(),
            )
        }
        CaptureKind::Tool {
            name,
            input,
            failed,
            result,
        } => {
            let effect = classify::tool_effect(name, input, *failed);
            let body = classify::tool_body_at(
                name,
                input,
                effect,
                result.as_deref(),
                event.cwd.as_deref().or(Some(layout.root())),
            );
            (
                SourceEvent::SessionTool,
                None,
                Importance::session_tool(effect),
                body,
            )
        }
        CaptureKind::Ended { reason } => (
            SourceEvent::SessionEnded,
            None,
            Importance::session_ended(),
            serde_json::json!({ "reason": reason }).to_string(),
        ),
    };
    let occurred_at = rfc3339_now();
    let feature = env.feature.clone().unwrap_or_default();
    Observation {
        event_id: event_id(
            &event.native_session_id,
            source_event,
            &occurred_at,
            std::process::id(),
        ),
        source_event: source_event.as_str().to_owned(),
        occurred_at,
        session_id: env.session_id.clone().unwrap_or_default(),
        native_session_id: event.native_session_id.clone(),
        provider: env
            .provider
            .clone()
            .unwrap_or_else(|| provider.id().to_owned()),
        ivar_version: env!("CARGO_PKG_VERSION").to_owned(),
        parent_feature: parent_feature(layout, &feature),
        repo: repo_of(event.cwd.as_deref(), env.session_path.as_deref()),
        feature,
        origin: origin.map_or_else(String::new, |o| o.as_str().to_owned()),
        importance,
        attempt_id: String::new(),
        body,
    }
}

fn repo_of(cwd: Option<&Utf8Path>, session_path: Option<&Utf8Path>) -> String {
    let relative = cwd
        .zip(session_path)
        .and_then(|(cwd, view)| cwd.strip_prefix(view).ok());
    relative
        .and_then(|path| path.components().next())
        .map_or_else(String::new, |first| first.as_str().to_owned())
}

fn parent_feature(layout: &Layout, feature: &str) -> String {
    let path = layout
        .ivar_dir()
        .join("features")
        .join(feature)
        .join("feature.json");
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|doc| doc.get("parent")?.as_str().map(str::to_owned))
        .unwrap_or_default()
}

pub(crate) fn sanitize_context(layout: &Layout) -> SanitizeContext {
    let values = std::fs::read_to_string(layout.root().join(".env"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('='))
        .map(|(_, value)| value.trim().trim_matches(['"', '\'']).to_owned())
        .filter(|value| value.chars().count() >= MIN_REDACTED_ENV_VALUE_CHARS)
        .collect();
    SanitizeContext::new(layout.root().to_path_buf(), values)
}

#[cfg(test)]
#[path = "../../../tests/unit/action/memory/capture.rs"]
mod tests;
