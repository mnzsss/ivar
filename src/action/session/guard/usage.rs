//! Graph-call and search-miss recording from guard hook payloads.

use crate::action::session::env::SessionEnv;
use crate::domain::graph::truncate_for_storage;
use crate::domain::graph::{MissEvent, MissKind, UsageEvent, UsageSource};
use crate::domain::guard::ToolRequest;
use crate::domain::memory_rank::asks_for_everything;
use crate::store::layout::Layout;
use crate::store::memory::usage::{self, MemoryMiss, MemoryMissKind, QueryRecord};
use camino::{Utf8Path, Utf8PathBuf};

const IVAR_SERVER_SUFFIXES: [&str; 2] = ["-ivar_graph_explore", "_ivar_graph_explore"];

/// Claude Code spells MCP tools `mcp__<server>__<tool>`; OpenCode and OMP
/// join the server (named `…ivar`) and tool with a single `_`.
pub(super) fn is_graph_explore_tool(tool: &str) -> bool {
    tool == "graph_explore"
        || tool.ends_with("__graph_explore")
        || IVAR_SERVER_SUFFIXES
            .iter()
            .any(|suffix| tool.ends_with(suffix))
}

/// The MCP server runs once per hall and cannot tell which session called
/// it; the hook's payload cwd can, so the hook stamps the session.
pub(super) fn record_graph_call_at(
    cwd: &Utf8Path,
    session_env: Option<&crate::action::session::env::SessionEnv>,
    ambient_session: Option<String>,
) {
    let Some((layout, session)) = session_layout(cwd, session_env, ambient_session) else {
        return;
    };
    let db_path = layout.graph_db();
    let Ok(db) = crate::store::graph::db::GraphDb::open_for_usage(db_path.as_std_path()) else {
        return;
    };
    let _ = db.record_usage(&UsageEvent {
        command: "graph_explore".to_owned(),
        source: UsageSource::Hook,
        duration_ms: 0,
        result_count: None,
        error: false,
        session: Some(session),
        query: None,
    });
}

/// How long after a graph call a search counts as a follow-up rather than an
/// unrelated later search.
pub(super) const FOLLOWUP_WINDOW_SECS: i64 = 120;

pub(super) fn record_search_miss_at(
    cwd: &Utf8Path,
    session_env: Option<&crate::action::session::env::SessionEnv>,
    ambient_session: Option<String>,
    pattern: &str,
) {
    if let Some((layout, session)) = session_layout(cwd, session_env, ambient_session) {
        record_search_miss(&layout, &session, pattern);
    }
}

/// Best-effort classification of one search-tool call as `skipped` or
/// `followup`. Every failure is swallowed: the guard's decision is already
/// made, and nothing here may change it or its exit code.
pub(super) fn record_search_miss(layout: &Layout, session: &str, pattern: &str) {
    let db_path = layout.graph_db();
    if !db_path.exists() {
        return;
    }
    let Ok(db) = crate::store::graph::db::GraphDb::open_for_usage(db_path.as_std_path()) else {
        return;
    };

    let miss = |kind, query| MissEvent {
        session: Some(session.to_owned()),
        kind,
        query,
        pattern: Some(pattern.to_owned()),
        reason: None,
    };
    let _ = match db.last_graph_call(session) {
        Ok(None) => db.record_miss(&miss(MissKind::Skipped, None)),
        Ok(Some(call))
            if crate::store::graph::db::types::now_timestamp() - call.ts
                <= FOLLOWUP_WINDOW_SECS
                && matches!(db.has_followup_for(&call), Ok(false)) =>
        {
            db.record_followup(&miss(MissKind::Followup, call.query.clone()), &call)
        }
        _ => Ok(()),
    };
}

pub(super) fn session_layout(
    cwd: &Utf8Path,
    session_env: Option<&SessionEnv>,
    ambient_session: Option<String>,
) -> Option<(Layout, String)> {
    let session = crate::action::graph::session::session_key_for(session_env, ambient_session)?;
    let layout = match session_env {
        Some(env) => Layout::at(env.hall.clone()),
        None => Layout::discover(cwd).ok().flatten()?,
    };
    Some((layout, session))
}

const MEMORY_QUERY_SUFFIXES: [&str; 3] =
    ["__memory_query", "-ivar_memory_query", "_ivar_memory_query"];
const MEMORY_DIRS: [&str; 2] = ["docs/memory", ".ivar/memory"];

pub(super) fn is_memory_query_tool(tool: &str) -> bool {
    tool == "memory_query"
        || MEMORY_QUERY_SUFFIXES
            .iter()
            .any(|suffix| tool.ends_with(suffix))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MemoryAccessKind {
    Read,
    Search,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MemoryAccess {
    pub pattern: String,
    pub kind: MemoryAccessKind,
}

pub(super) fn memory_access(request: &ToolRequest, cwd: &Utf8Path) -> Option<MemoryAccess> {
    if request.writes {
        return None;
    }
    let path_arg = request
        .input
        .get("path")
        .and_then(serde_json::Value::as_str)
        .map(Utf8PathBuf::from);
    let tool = request.tool.to_ascii_lowercase();
    let structured_search = tool == "grep" || tool == "glob";
    let searches_cwd = structured_search && path_arg.is_none() && request.targets.is_empty();
    let search_text = if structured_search {
        None
    } else {
        request.search_pattern.clone()
    };
    let searching = structured_search || request.search_pattern.is_some();
    let in_memory = |candidate: &str| MEMORY_DIRS.iter().any(|dir| under_dir(candidate, dir));
    let paths: Vec<Utf8PathBuf> = request
        .targets
        .iter()
        .cloned()
        .chain(path_arg)
        .chain(searches_cwd.then(|| cwd.to_owned()))
        .map(|p| if p.is_absolute() { p } else { cwd.join(p) })
        .filter(|p| in_memory(p.as_str()))
        .collect();
    let text = search_text.filter(|text| in_memory(text));
    let pattern = paths
        .first()
        .map(ToString::to_string)
        .or_else(|| text.clone())?;
    // A search whose every memory target is an existing file is the agent
    // reading a page with `grep -n` instead of Read; anything else, including
    // a target that does not exist, still searches.
    let text_paths: Vec<Utf8PathBuf> = text
        .as_deref()
        .map(|text| memory_tokens(text, cwd))
        .unwrap_or_default();
    let names_only_files = (text.is_none() || !text_paths.is_empty())
        && paths.iter().chain(&text_paths).all(|p| p.is_file());
    let kind = if searching && !names_only_files {
        MemoryAccessKind::Search
    } else {
        MemoryAccessKind::Read
    };
    Some(MemoryAccess { pattern, kind })
}

/// The words of a bash search command that name a memory path, resolved
/// against `cwd`. Whitespace tokenising: a quoted path with spaces is misread
/// and so resolves to nothing, which classifies the search as a search.
fn memory_tokens(command: &str, cwd: &Utf8Path) -> Vec<Utf8PathBuf> {
    command
        .split_whitespace()
        .map(|word| word.trim_matches(['\'', '"']))
        .filter(|word| MEMORY_DIRS.iter().any(|dir| under_dir(word, dir)))
        .map(|word| {
            let path = Utf8PathBuf::from(word);
            if path.is_absolute() {
                path
            } else {
                cwd.join(path)
            }
        })
        .collect()
}

fn under_dir(candidate: &str, dir: &str) -> bool {
    let bytes = candidate.as_bytes();
    candidate.match_indices(dir).any(|(start, _)| {
        let before = start.checked_sub(1).and_then(|i| bytes.get(i).copied());
        let after = bytes.get(start + dir.len()).copied();
        before.is_none_or(|b| {
            b == b'/' || b == b'=' || b == b'"' || b == b'\'' || b.is_ascii_whitespace()
        }) && after.is_none_or(|b| b == b'/' || b == b'"' || b == b'\'' || b.is_ascii_whitespace())
    })
}

/// Never creates the file and gives up on a busy database after 50 ms: the
/// guard's decision and latency must not depend on recording.
fn open_memory(layout: &Layout) -> Option<rusqlite::Connection> {
    let conn = rusqlite::Connection::open_with_flags(
        layout.memory_db().as_std_path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    conn.busy_timeout(std::time::Duration::from_millis(50))
        .ok()?;
    Some(conn)
}

pub(super) fn record_memory_call_at(
    cwd: &Utf8Path,
    session_env: Option<&SessionEnv>,
    ambient_session: Option<String>,
    query: Option<&str>,
) {
    let Some((layout, session)) = session_layout(cwd, session_env, ambient_session) else {
        return;
    };
    let Some(conn) = open_memory(&layout) else {
        return;
    };
    let _ = usage::record_query(
        &conn,
        &QueryRecord {
            source: "hook".into(),
            session: Some(session),
            query: query.map(truncate_for_storage).unwrap_or_default(),
            filters: "{}".into(),
            page_count: 0,
            observation_count: 0,
            duration_ms: 0,
            error: false,
        },
    );
}

pub(super) fn record_memory_access_at(
    cwd: &Utf8Path,
    session_env: Option<&SessionEnv>,
    ambient_session: Option<String>,
    access: &MemoryAccess,
) -> bool {
    let Some((layout, session)) = session_layout(cwd, session_env, ambient_session) else {
        return false;
    };
    let Some(conn) = open_memory(&layout) else {
        return false;
    };
    let miss = |kind, usage_id, query| MemoryMiss {
        kind,
        session: Some(session.clone()),
        query,
        filters: None,
        pattern: Some(truncate_for_storage(&access.pattern)),
        usage_id,
        fallback: false,
    };
    match usage::last_query(&conn, &session) {
        Ok(Some(last))
            if crate::store::graph::db::types::now_timestamp() - last.ts
                <= FOLLOWUP_WINDOW_SECS =>
        {
            // A list asked for no words, so searching after it follows no failed query.
            if access.kind == MemoryAccessKind::Search
                && !last.query.as_deref().is_some_and(asks_for_everything)
                && matches!(usage::has_followup_for(&conn, last.usage_id), Ok(false))
            {
                let _ = usage::record_miss(
                    &conn,
                    &miss(MemoryMissKind::Followup, Some(last.usage_id), last.query),
                );
            }
            false
        }
        Ok(_) => usage::record_skipped(&conn, &miss(MemoryMissKind::Skipped, None, None))
            .unwrap_or(false),
        Err(_) => false,
    }
}

pub(super) const MEMORY_QUERY_HINT: &str = "ivar: this reads hall memory without a recent memory_query. Run memory_query (or `ivar memory query \"<text>\"`) first: it ranks the decisions, gotchas and procedures that apply. Then read those pages.";

pub(super) fn with_hint(context: Option<String>, hint: Option<&str>) -> Option<String> {
    match (context, hint) {
        (Some(context), Some(hint)) => Some(format!("{context}\n\n{hint}")),
        (None, Some(hint)) => Some(hint.to_owned()),
        (context, None) => context,
    }
}
