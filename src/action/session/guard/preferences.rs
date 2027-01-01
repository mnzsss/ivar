//! Connect allowed tool calls to preference notices.

use camino::Utf8Path;
use serde_json::Value;

use super::{Evaluation, canonicalize_lenient, hall_of, resolve_target};
use crate::action::memory::mcp::written_preference_path;
use crate::action::memory::preference_state::{preference_state_dir, take_notice};
use crate::action::session::instructions::file_key;
use crate::domain::guard::{GuardDecision, ToolRequest};
use crate::domain::memory_page::is_preference_path;
use crate::domain::session::{epoch_secs_from_rfc3339, rfc3339_now};
use crate::store::layout::Layout;

const PAGE_TOOLS: [&str; 3] = [
    "memory_write_page",
    "memory_patch_page",
    "memory_delete_page",
];

pub(super) fn claim(evaluation: &Evaluation, deliver: bool) -> Option<String> {
    if !matches!(evaluation.decision, GuardDecision::Allow) {
        return None;
    }
    let cwd = evaluation.cwd.as_deref()?;
    let layout = hall_of(evaluation)?;
    let dir = preference_state_dir(evaluation.session_env.as_ref(), &layout);
    let key = file_key(evaluation.request.agent.as_deref().unwrap_or("main"));
    let own = own_pages(&evaluation.request, cwd, &layout);
    let now = epoch_secs_from_rfc3339(&rfc3339_now())?;
    take_notice(&layout, &dir, &key, &own, deliver, now)
}

/// The guard sees recognized writes before the tools run. A shell command it
/// cannot identify as a write can still cause a notice to the writer.
fn own_pages(request: &ToolRequest, cwd: &Utf8Path, layout: &Layout) -> Vec<String> {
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
    let root = canonicalize_lenient(layout.root());
    request
        .targets
        .iter()
        .filter_map(|target| resolve_target(Some(cwd), target))
        .filter_map(|target| Some(target.strip_prefix(&root).ok()?.to_string()))
        .filter(|path| is_preference_path(path))
        .collect()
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
