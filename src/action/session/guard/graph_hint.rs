//! The one-time nudge from a repo search to the code graph.
//!
//! An agent that searches a repo before it asks the graph anything gets one
//! line of context naming `graph_explore`. An empty marker file per agent
//! records that the agent is settled: it asked the graph, or it was hinted.
//! Everything here is best effort: an error means no hint, and nothing here
//! changes the guard's decision.

use std::time::Duration;

use camino::{Utf8Path, Utf8PathBuf};

use super::Evaluation;
use super::set::{canonicalize_lenient, within};
use super::usage::{is_graph_explore_tool, memory_access};
use crate::action::session::instructions::{file_key, older_than, state_dir, touched_paths};
use crate::domain::guard::{GuardDecision, ToolRequest};
use crate::domain::provider::Provider;
use crate::infra::fs;
use crate::providers::search::{runs_git_grep, runs_ivar_graph};
use crate::store::layout::Layout;

/// Claude inlines about 10,000 chars of hook context and a full instruction
/// slice takes 9,500 of them, so this stays under 500 with its separator.
pub(super) const GRAPH_EXPLORE_HINT: &str = "ivar: this searches a repo before asking the code graph anything. Call graph_explore (the hall's ivar MCP tool), or run `ivar graph explore \"<symbols or paths>\"`: one answer gives the source, the callers and the blast radius. To read a feature branch, put its worktree path in the tool's query, or run the command from there. Keep grep for proof and for text the graph does not index.";

/// Age after which the next new agent removes a marker. The hall's own marker
/// directory outlives every session, so it would otherwise only grow.
const MARKER_TTL: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Whether this call carries [`GRAPH_EXPLORE_HINT`]: the agent's first search
/// of a repo, when it has not asked the graph yet. A graph call settles the
/// agent without a hint.
pub(super) fn claim(provider: Provider, evaluation: &Evaluation) -> bool {
    let request = &evaluation.request;
    let Some(cwd) = evaluation.cwd.as_deref() else {
        return false;
    };
    let asks_graph = asks_graph(request);
    if !matches!(evaluation.decision, GuardDecision::Allow)
        || !(asks_graph || searches_code(request, cwd))
    {
        return false;
    }
    let layout = match &evaluation.session_env {
        Some(env) => Layout::at(env.hall.clone()),
        None => match Layout::discover(cwd) {
            Ok(Some(layout)) => layout,
            _ => return false,
        },
    };
    if !layout.graph_db().exists() || !(asks_graph || reaches_a_repo(request, cwd, &layout)) {
        return false;
    }
    let dir = marker_dir(provider, evaluation, &layout);
    settle(&dir, request.agent.as_deref().unwrap_or("main")) && !asks_graph
}

fn asks_graph(request: &ToolRequest) -> bool {
    is_graph_explore_tool(&request.tool) || bash_command(request).is_some_and(runs_ivar_graph)
}

/// `git grep` counts here and not in `search_pattern`: that field feeds
/// `ivar graph misses`, where the `git grep` a task packet asks for as proof
/// would read as a follow-up to an unhelpful graph answer.
fn searches_code(request: &ToolRequest, cwd: &Utf8Path) -> bool {
    (request.search_pattern.is_some() || bash_command(request).is_some_and(runs_git_grep))
        && memory_access(request, cwd).is_none()
}

fn bash_command(request: &ToolRequest) -> Option<&str> {
    if !request.tool.eq_ignore_ascii_case("bash") {
        return None;
    }
    request.input.get("command")?.as_str()
}

/// Whether the search names, or runs in, a repo of the hall. Links resolve, so
/// a session view's `<view>/<repo>` counts as the checkout it points at.
fn reaches_a_repo(request: &ToolRequest, cwd: &Utf8Path, layout: &Layout) -> bool {
    let repos = canonicalize_lenient(&layout.repos_dir());
    touched_paths(&request.input, cwd)
        .iter()
        .any(|path| within(&canonicalize_lenient(path), &repos))
}

/// The session's view dir when there is one, because that is where a sandboxed
/// session may write; else the hall, for an agent opened at the hall root.
fn marker_dir(provider: Provider, evaluation: &Evaluation, layout: &Layout) -> Utf8PathBuf {
    match &evaluation.session_env {
        Some(env) => state_dir(&env.view_dir, provider).with_file_name("graph-hint"),
        None => layout.graph_hint_dir(),
    }
}

/// Create `agent`'s marker. `true` only for the call that created it, so two
/// searches at once never both carry the hint. Only that call prunes, so a
/// settled agent's later calls never list the directory.
fn settle(dir: &Utf8Path, agent: &str) -> bool {
    if fs::ensure_dir(dir).is_err() || fs::create_new_text(&dir.join(file_key(agent)), "").is_err()
    {
        return false;
    }
    for marker in fs::read_dir(dir).unwrap_or_default() {
        if older_than(&marker, MARKER_TTL) {
            fs::remove_file(&marker).ok();
        }
    }
    true
}
