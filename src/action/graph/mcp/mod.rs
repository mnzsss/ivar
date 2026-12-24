//! Pure synchronous stdio JSON-RPC MCP server for codebase dependency graph queries.
//!
//! Conforms strictly to MCP specification 2024-11-05. Advertises `graph_explore` alone by
//! default, or every graph tool on request. Operates synchronously over standard I/O streams.

pub mod client;
pub mod dispatch;
mod dispatch_support;
mod explore_output;
pub mod tools;
pub mod workspace;
mod worktree_scope;

use std::io::{self, BufRead, Write};
use std::path::Path;

use camino::Utf8Path;
use serde_json::{Value, json};

use crate::action::graph::freshness::ensure_session_freshness_watched;
use crate::action::graph::provenance::index_notice;
use crate::action::graph::session::{SessionView, resolve_session_key, resolve_session_view};
use crate::action::mcp::groups::ToolGroup;
use crate::action::mcp::output;
use crate::action::mcp::{context_inspect, context_suggest};
use crate::domain::graph::{UsageEvent, UsageSource, truncate_for_storage};
use crate::store::graph::db::GraphDb;
use crate::store::layout::Layout;
pub use client::McpClient;
pub use dispatch::*;
pub(super) use dispatch_support::label_layers;
pub use tools::*;
pub(super) use worktree_scope::{Scoped, scope_query};
/// Sent on `initialize`. Hosts that show MCP tools as one-line devices (omp) may
/// never put it in front of the model, so the `graph_explore` description and
/// every answer repeat the parts that change behaviour.
const INSTRUCTIONS: &str = "\
Code graph of this hall: every symbol, call, import and HTTP route, parsed with \
tree-sitter and kept in SQLite.

graph_explore is Read-equivalent. Give it symbol names, file or directory paths, or a \
short intent, several at once, and it returns the verbatim, line-numbered source of the \
relevant files, who depends on them, and the call path between the symbols you name.
- Call it before you Read or grep, and before you edit.
- Treat the source it returns as already Read: do not Read those files again.
- When an answer lists files under \"Not shown\", call graph_explore with those paths or \
names instead of reading them.
- Trust its callers and blast radius; a grep only adds files outside the index.
- A file changed since the last index comes back whole and flagged, so its source stays \
current.

If a graph answer was empty or did not actually help (the wrong symbol, a stale result, \
a call you expected but did not see), call graph_feedback with the query you asked and why \
it fell short, instead of silently falling back to grep.

Structured compact and JSON exploration responses are byte-bounded. When a \
response reports partial output, follow its next graph_explore arguments to \
inspect omitted evidence; partial does not mean that other callers do not exist.

Every read-only tool bounds its answer. An answer over max_bytes (default 24000) is cut and \
followed by a block naming the cursor: repeat the same call with that cursor for the next \
part. fields keeps only the named keys of a JSON answer; errors and evidence always stay. \
_meta[\"ivar/output\"] gives the measured bytes, truncated and next_cursor of every answer.";
/// Runs the MCP server loop advertising every graph tool.
pub fn run_mcp_server<R, W, F>(
    db: &GraphDb,
    hall_root: Option<&Path>,
    reader: R,
    writer: W,
    refresh_index: F,
) -> io::Result<()>
where
    R: BufRead,
    W: Write,
    F: FnMut(Option<&str>) -> Result<Value, String>,
{
    run_mcp_server_with_tools(
        db,
        hall_root,
        ToolSurface::All,
        reader,
        writer,
        refresh_index,
    )
}

/// Runs the MCP server loop synchronously reading newline-delimited JSON-RPC from `reader`
/// and writing JSON-RPC responses to `writer`, advertising the tools in `tools`.
pub fn run_mcp_server_with_tools<R, W, F>(
    db: &GraphDb,
    hall_root: Option<&Path>,
    tools: ToolSurface,
    reader: R,
    writer: W,
    refresh_index: F,
) -> io::Result<()>
where
    R: BufRead,
    W: Write,
    F: FnMut(Option<&str>) -> Result<Value, String>,
{
    serve(
        db,
        hall_root,
        Surface {
            tools,
            groups: None,
        },
        reader,
        writer,
        refresh_index,
        None,
    )
}

/// Runs the MCP server loop with an active file watcher on `watch`.
pub fn run_mcp_server_watched<R, W, F>(
    db: &GraphDb,
    hall_root: Option<&Path>,
    surface: Surface<'_>,
    reader: R,
    writer: W,
    refresh_index: F,
    watch: &mut crate::action::graph::watch::Watch,
) -> io::Result<()>
where
    R: BufRead,
    W: Write,
    F: FnMut(Option<&str>) -> Result<Value, String>,
{
    serve(
        db,
        hall_root,
        surface,
        reader,
        writer,
        refresh_index,
        Some(watch),
    )
}

fn serve<R, W, F>(
    db: &GraphDb,
    hall_root: Option<&Path>,
    surface: Surface<'_>,
    reader: R,
    mut writer: W,
    mut refresh_index: F,
    mut watch: Option<&mut crate::action::graph::watch::Watch>,
) -> io::Result<()>
where
    R: BufRead,
    W: Write,
    F: FnMut(Option<&str>) -> Result<Value, String>,
{
    let _ = db.prune(super::MISS_RETENTION_DAYS);
    let instance = uuid::Uuid::new_v4();
    let mut client: Option<McpClient> = None;
    for line_res in reader.lines() {
        let line = line_res?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if let Ok(req) = serde_json::from_str::<Value>(trimmed) {
            client::track_client(&mut client, &req, instance);
            if let Some(resp) = handle_json_rpc(
                db,
                hall_root,
                surface,
                &req,
                &mut refresh_index,
                watch.as_deref_mut(),
                client.as_ref(),
            ) {
                let bytes = serde_json::to_vec(&resp)?;
                writer.write_all(&bytes)?;
                writer.write_all(b"\n")?;
                writer.flush()?;
            }
        } else {
            let err_resp = json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": {
                    "code": -32700,
                    "message": "Parse error: invalid JSON"
                }
            });
            let bytes = serde_json::to_vec(&err_resp)?;
            writer.write_all(&bytes)?;
            writer.write_all(b"\n")?;
            writer.flush()?;
        }
    }

    Ok(())
}

/// Dispatches a single JSON-RPC request and produces a response value (or None for notifications).
pub fn handle_json_rpc<F>(
    db: &GraphDb,
    hall_root: Option<&Path>,
    surface: Surface<'_>,
    req: &Value,
    refresh_index: &mut F,
    watch: Option<&mut crate::action::graph::watch::Watch>,
    client: Option<&McpClient>,
) -> Option<Value>
where
    F: FnMut(Option<&str>) -> Result<Value, String>,
{
    let cwd = camino::Utf8PathBuf::from_path_buf(std::env::current_dir().unwrap_or_default())
        .unwrap_or_default();
    handle_json_rpc_as(
        db,
        Workdir {
            hall_root,
            cwd: &cwd,
        },
        surface,
        req,
        refresh_index,
        watch,
        client,
    )
}

#[cfg(test)]
fn handle_json_rpc_at<F>(
    db: &GraphDb,
    hall_root: Option<&Path>,
    cwd: &camino::Utf8Path,
    tools: ToolSurface,
    req: &Value,
    refresh_index: &mut F,
    watch: Option<&mut crate::action::graph::watch::Watch>,
) -> Option<Value>
where
    F: FnMut(Option<&str>) -> Result<Value, String>,
{
    handle_json_rpc_as(
        db,
        Workdir { hall_root, cwd },
        Surface {
            tools,
            groups: None,
        },
        req,
        refresh_index,
        watch,
        None,
    )
}

/// Where a call runs: the hall its memory tools use and the directory it was made from.
#[derive(Clone, Copy)]
struct Workdir<'a> {
    hall_root: Option<&'a Path>,
    cwd: &'a camino::Utf8Path,
}

/// The tool a `tools/call` request names.
struct Call<'a> {
    id: Option<&'a Value>,
    name: &'a str,
    args: &'a Value,
}

fn handle_json_rpc_as<F>(
    db: &GraphDb,
    workdir: Workdir<'_>,
    surface: Surface<'_>,
    req: &Value,
    refresh_index: &mut F,
    watch: Option<&mut crate::action::graph::watch::Watch>,
    client: Option<&McpClient>,
) -> Option<Value>
where
    F: FnMut(Option<&str>) -> Result<Value, String>,
{
    let id = req.get("id").cloned();
    let method = req.get("method").and_then(Value::as_str)?;

    // If id is null or missing, it's a notification: no response unless error or specified
    if id.is_none() && method.starts_with("notifications/") {
        return None;
    }

    match method {
        "initialize" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": {
                    "tools": {}
                },
                "serverInfo": {
                    "name": "ivar",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": format!("{INSTRUCTIONS}\n\n{}", crate::action::memory::mcp::instructions_for(
                    client.map_or("unknown", |c| c.provider.as_str()),
                    workdir.hall_root.is_some_and(|root| {
                        Utf8Path::from_path(root)
                            .is_some_and(|root| crate::infra::fs::is_file(&Layout::at(root).manifest()).unwrap_or(false))
                    }) && crate::action::upgrade::notice::chat_enabled(),
                ))
            }
        })),

        "notifications/initialized" | "initialized" => None,

        "ping" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {}
        })),

        "tools/list" => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "tools": list_tools_in(surface.tools, surface.groups)
            }
        })),

        "tools/call" => {
            let params = req.get("params");
            let Some(name) = params.and_then(|p| p.get("name")).and_then(Value::as_str) else {
                return Some(missing_tool_name(id.as_ref()));
            };
            let tool_args = params
                .and_then(|p| p.get("arguments"))
                .cloned()
                .unwrap_or(json!({}));
            if let Some(group) = ToolGroup::of(name)
                && surface
                    .groups
                    .is_some_and(|enabled| !enabled.contains(&group))
            {
                return Some(tool_error(
                    id.as_ref(),
                    &format!(
                        "`{name}` is in the `{group}` tool group, which this server does not serve"
                    ),
                ));
            }
            let response = tool_call_response(
                db,
                workdir,
                &Call {
                    id: id.as_ref(),
                    name,
                    args: &tool_args,
                },
                refresh_index,
                watch,
                client,
            );
            Some(
                output::apply(name, &tool_args, is_read_only(name), response)
                    .unwrap_or_else(|message| tool_error(id.as_ref(), &message)),
            )
        }

        _ => Some(json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32601,
                "message": format!("Method not found: {method}")
            }
        })),
    }
}

/// Whether `name` is a tool that only reads, so a cursor may repeat its call.
fn is_read_only(name: &str) -> bool {
    static READ_ONLY: std::sync::OnceLock<std::collections::HashSet<String>> =
        std::sync::OnceLock::new();
    READ_ONLY
        .get_or_init(|| {
            list_tools(ToolSurface::All)
                .as_array()
                .into_iter()
                .flatten()
                .filter(|tool| {
                    tool.get("annotations")
                        .and_then(|annotations| annotations.get("readOnlyHint"))
                        == Some(&Value::Bool(true))
                })
                .filter_map(|tool| tool.get("name").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .contains(name)
}

fn tool_call_response<F>(
    db: &GraphDb,
    Workdir { hall_root, cwd }: Workdir<'_>,
    call: &Call<'_>,
    refresh_index: &mut F,
    watch: Option<&mut crate::action::graph::watch::Watch>,
    client: Option<&McpClient>,
) -> Value
where
    F: FnMut(Option<&str>) -> Result<Value, String>,
{
    let Call {
        id,
        name,
        args: tool_args,
    } = *call;
    if matches!(name, context_inspect::NAME | context_suggest::NAME) {
        return context_tool_response(id, hall_root, cwd, name, tool_args);
    }

    if crate::action::memory::mcp::is_memory_tool(name) {
        return memory_tool_response(id, hall_root, cwd, name, tool_args, client);
    }

    let started = std::time::Instant::now();
    let query = dispatch::explore_query(tool_args).map(|q| truncate_for_storage(&q));
    let (session, notice, outcome) =
        call_tool_in_session(db, hall_root, cwd, name, tool_args, refresh_index, watch);
    let _ = db.record_usage(&UsageEvent {
        command: usage_command(name),
        source: UsageSource::Mcp,
        duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        result_count: outcome.as_ref().ok().and_then(|(_, count)| *count),
        error: outcome.is_err(),
        session,
        query,
    });
    match outcome {
        Ok((text_content, _)) => {
            // The notice is its own block: JSON and compact answers stay parseable.
            let mut content = vec![json!({"type": "text", "text": text_content})];
            content.extend(notice.map(|text| json!({"type": "text", "text": text})));
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "content": content }
            })
        }
        Err(err_msg) => tool_error(id, &err_msg),
    }
}

fn missing_tool_name(id: Option<&Value>) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": -32602,
            "message": "Missing required parameter 'name'"
        }
    })
}

fn context_tool_response(
    id: Option<&Value>,
    hall_root: Option<&Path>,
    cwd: &camino::Utf8Path,
    name: &str,
    args: &Value,
) -> Value {
    let Some(root) = hall_root.and_then(camino::Utf8Path::from_path) else {
        return tool_error(id, "context tools need a UTF-8 hall path");
    };
    let result = if name == context_suggest::NAME {
        context_suggest::call(root, args)
    } else {
        context_inspect::call(root, cwd, args)
    };
    match result {
        Ok(result) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "content": [{ "type": "text", "text": result.to_string() }] }
        }),
        Err(message) => tool_error(id, message),
    }
}

fn memory_tool_response(
    id: Option<&Value>,
    hall_root: Option<&Path>,
    cwd: &camino::Utf8Path,
    name: &str,
    args: &Value,
    client: Option<&McpClient>,
) -> Value {
    let Some(root) = hall_root else {
        return tool_error(id, "memory tools need a hall");
    };
    let Ok(utf8_root) = camino::Utf8PathBuf::from_path_buf(root.to_path_buf()) else {
        return tool_error(
            id,
            "the hall path is not valid UTF-8, so memory tools cannot address it",
        );
    };
    let layout = Layout::at(utf8_root);
    let caller = crate::action::memory::mcp::caller_for(&layout, cwd, client);
    match crate::action::memory::mcp::call_noticed(&layout, name, args, &caller) {
        Ok((text, notice)) => {
            // The notice is its own block: the answer's JSON stays parseable.
            let mut content = vec![json!({"type": "text", "text": text})];
            content.extend(notice.map(|text| json!({"type": "text", "text": text})));
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "content": content }
            })
        }
        Err(message) => tool_error(id, &message),
    }
}

type ToolOutcome = Result<(String, Option<usize>), String>;

/// The session a call ran in and the index-commit notice to ship with its answer.
struct HallSession {
    key: Option<String>,
    notice: Option<String>,
}

fn call_tool_in_session<F>(
    db: &GraphDb,
    hall_root: Option<&Path>,
    cwd: &camino::Utf8Path,
    name: &str,
    args: &Value,
    refresh_index: &mut F,
    watch: Option<&mut crate::action::graph::watch::Watch>,
) -> (Option<String>, Option<String>, ToolOutcome)
where
    F: FnMut(Option<&str>) -> Result<Value, String>,
{
    let refreshed = hall_root.map_or(
        Ok(HallSession {
            key: None,
            notice: None,
        }),
        |root| refresh_hall_session(db, root, cwd, watch),
    );
    match refreshed {
        Ok(HallSession { key, notice }) => {
            let outcome =
                dispatch_tool_call(db, hall_root, key.as_deref(), name, args, refresh_index);
            (key, notice, outcome)
        }
        Err(err) => (None, None, Err(err)),
    }
}

fn usage_command(name: &str) -> String {
    let known = list_tools(ToolSurface::All)
        .as_array()
        .is_some_and(|tools| tools.iter().any(|tool| tool["name"] == name));
    if known { name } else { "unknown" }.to_owned()
}

fn refresh_hall_session(
    db: &GraphDb,
    hall_root: &Path,
    cwd: &camino::Utf8Path,
    watch: Option<&mut crate::action::graph::watch::Watch>,
) -> Result<HallSession, String> {
    let layout =
        Layout::at(camino::Utf8PathBuf::from_path_buf(hall_root.to_path_buf()).unwrap_or_default());
    let leader = watch.map(|w| w.probe(db));
    refresh_session(db, &layout, cwd, leader)
}

fn refresh_session(
    db: &GraphDb,
    layout: &Layout,
    cwd: &camino::Utf8Path,
    leader: Option<crate::action::graph::watch::LeaderState>,
) -> Result<HallSession, String> {
    let view = resolve_session_view(layout, cwd)
        .map_err(|err| format!("could not resolve the ivar session for this call: {err}"))?;
    ensure_session_freshness_watched(db, layout, &view, leader).map_err(|err| match &view {
        SessionView::Base { .. } => format!("could not reset the graph to the base view: {err}"),
        SessionView::FeatureSession { feature_name, .. } => format!(
            "the feature layer for `{feature_name}` could not be refreshed, so the graph would answer from stale or base code: {err}"
        ),
    })?;
    Ok(HallSession {
        key: resolve_session_key(cwd),
        notice: index_notice(db, &crate::git::System, &view),
    })
}

fn tool_error(id: Option<&Value>, err_msg: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": [
                {
                    "type": "text",
                    "text": format!("Error: {err_msg}")
                }
            ],
            "isError": true
        }
    })
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/graph/mcp.rs"]
mod tests;
