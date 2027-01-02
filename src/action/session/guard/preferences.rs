//! Connect allowed tool calls to preference notices.

use camino::{Utf8Path, Utf8PathBuf};
use serde::Deserialize;
use serde_json::Value;

use super::{Evaluation, hall_of, resolve_target};
use crate::action::memory::mcp::written_preference_path;
use crate::action::memory::preference_fetch::start_if_due;
use crate::action::memory::preference_state::{
    CompletedWrite, NoticeMode, NoticeSnapshot, preference_notice, preference_state_dir,
    take_notice,
};
use crate::action::session::instructions::file_key;
use crate::domain::guard::{GuardDecision, GuardOutcome, ToolRequest};
use crate::domain::memory_page::is_preference_path;
use crate::domain::provider::Provider;
use crate::domain::session::{epoch_secs_from_rfc3339, rfc3339_now};
use crate::store::layout::Layout;

const PAGE_TOOLS: [&str; 3] = [
    "memory_write_page",
    "memory_patch_page",
    "memory_delete_page",
];

pub(super) fn claim(provider: Provider, evaluation: &Evaluation, deliver: bool) -> Option<String> {
    if !matches!(evaluation.decision, GuardDecision::Allow) {
        return None;
    }
    let (layout, dir, key) = location(evaluation)?;
    let now = epoch_secs_from_rfc3339(&rfc3339_now())?;
    let own = if provider == Provider::OpenCode {
        Vec::new()
    } else {
        own_pages(&evaluation.request, evaluation.cwd.as_deref(), &layout)
    };
    let notice = take_notice(&layout, &dir, &key, &own, deliver, now);
    // The child resolves the same state directory from its working directory.
    let from = evaluation
        .session_env
        .as_ref()
        .map_or_else(|| layout.root(), |env| env.view_dir.as_path());
    if std::env::var("IVAR_REMOTE_PREFERENCES").as_deref() == Ok("1") {
        start_if_due(&layout, &dir, from, now);
    }
    notice
}

fn own_pages(request: &ToolRequest, cwd: Option<&Utf8Path>, layout: &Layout) -> Vec<String> {
    if let Some(tool) = page_tool(&request.tool) {
        let path = if tool == "memory_write_page" {
            written_preference_path(&request.input)
        } else {
            request
                .input
                .get("path")
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        return path
            .into_iter()
            .filter(|path| is_preference_path(path))
            .collect();
    }
    if !request.writes {
        return Vec::new();
    }
    request
        .targets
        .iter()
        .filter_map(|target| resolve_target(cwd, target))
        .filter_map(|target| {
            target
                .strip_prefix(layout.root())
                .ok()
                .map(ToString::to_string)
        })
        .filter(|path| is_preference_path(path))
        .collect()
}

#[derive(Deserialize)]
struct OpenCodeNotice {
    #[serde(default)]
    result: Option<String>,
    #[serde(default)]
    ack: Option<NoticeSnapshot>,
}

pub(crate) fn opencode_notice(stdin: &str) -> GuardOutcome {
    GuardOutcome {
        body: opencode_update(stdin).unwrap_or_default(),
        exit_zero: true,
    }
}

fn opencode_update(stdin: &str) -> Option<String> {
    let input: OpenCodeNotice = serde_json::from_str(stdin).ok()?;
    let evaluation = super::evaluate(
        Provider::OpenCode,
        stdin,
        std::env::var("IVAR_SESSION_ID").ok().as_deref(),
        super::guard_home().as_deref(),
    )
    .ok()?;
    let (layout, dir, key) = location(&evaluation)?;
    let now = epoch_secs_from_rfc3339(&rfc3339_now())?;
    let result: Option<Value> = input.result.and_then(|raw| serde_json::from_str(&raw).ok());
    let mode = match input.ack {
        Some(snapshot) => NoticeMode::Acknowledge(snapshot),
        None => NoticeMode::Preview(
            result
                .as_ref()
                .and_then(|result| completed_write(&evaluation.request, result)),
        ),
    };
    let notice = preference_notice(&layout, &dir, &key, mode, now)?;
    serde_json::to_string(&notice).ok()
}

fn location(evaluation: &Evaluation) -> Option<(Layout, Utf8PathBuf, String)> {
    let layout = hall_of(evaluation)?;
    let dir = preference_state_dir(evaluation.session_env.as_ref(), &layout);
    let key = file_key(evaluation.request.agent.as_deref().unwrap_or("main"));
    Some((layout, dir, key))
}

/// Only the memory tools report which version their operation published.
fn completed_write<'a>(request: &ToolRequest, result: &'a Value) -> Option<CompletedWrite<'a>> {
    let tool = page_tool(&request.tool)?;
    let path = result.get("path")?.as_str()?;
    let target = if tool == "memory_write_page" {
        written_preference_path(&request.input)?
    } else {
        request.input.get("path")?.as_str()?.to_owned()
    };
    if target != path || !is_preference_path(path) {
        return None;
    }
    let hash = if tool == "memory_delete_page" {
        result.get("indexed")?.as_bool()?;
        None
    } else {
        if result.get("changed")?.as_bool()? {
            Some(result.get("hash")?.as_str()?)
        } else {
            return None;
        }
    };
    Some(CompletedWrite { path, hash })
}

/// Claude Code and Codex separate tool and server with two underscores;
/// OpenCode and OMP use one. Other memory servers can have the same tool name.
fn page_tool(tool: &str) -> Option<&'static str> {
    PAGE_TOOLS.into_iter().find(|name| {
        tool.strip_suffix(name).is_some_and(|server| {
            server.is_empty() || server.ends_with("ivar__") || server.ends_with("ivar_")
        })
    })
}
