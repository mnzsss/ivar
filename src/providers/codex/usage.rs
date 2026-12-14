//! Usage from a Codex rollout file, the same file whether the CLI or
//! `codex app-server` under T3 writes it.

use std::collections::BTreeMap;
use std::io;

use serde_json::Value;

use crate::domain::context::usage::{Declaration, Harness, Parsed, Request};

pub const DECLARATION: Declaration = Declaration {
    harness_version: Harness::Codex.verified_telemetry_version(),
    fields: &[
        "input",
        "cache_read",
        "cache_write",
        "output",
        "tool_calls",
        "model",
        "context_window",
    ],
    coverage: "one request per response_id; per-request tool calls and cost are unknown; \
               an attempt that returned no usage is not seen; latency is deferred",
};

/// The rollout's own id and, for a subagent's rollout, the id of the thread
/// that spawned it, read from its first line. `None` when that line is not a
/// `session_meta` with an id.
#[must_use]
pub fn identity(first_line: &str) -> Option<(String, Option<String>)> {
    let row: Value = serde_json::from_str(first_line).ok()?;
    if row.get("type").and_then(Value::as_str) != Some("session_meta") {
        return None;
    }
    let payload = row.get("payload")?;
    let parent = payload
        .pointer("/source/subagent/thread_spawn/parent_thread_id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Some((text(payload, "id")?, parent))
}

/// Parse one rollout.
///
/// A `token_usage_record` names its response, so a repeated one counts once.
/// Rollouts without records fall back to `token_count` events, which repeat the
/// last usage when nothing new was spent: only a moved running total counts.
pub fn parse(lines: impl Iterator<Item = io::Result<String>>) -> Parsed {
    let mut out = Parsed::default();
    let mut records: BTreeMap<String, Request> = BTreeMap::new();
    let mut counted: Vec<Request> = Vec::new();
    let mut total = None;
    let mut window = None;
    let mut model = None;
    let mut tools = 0;
    for line in lines {
        let Some(row) = line
            .ok()
            .and_then(|l| serde_json::from_str::<Value>(&l).ok())
        else {
            out.lost_lines += 1;
            continue;
        };
        let payload = row.get("payload").unwrap_or(&Value::Null);
        let at = text(&row, "timestamp");
        match row.get("type").and_then(Value::as_str) {
            Some("session_meta") => {
                out.harness_version = text(payload, "cli_version");
                out.host = text(payload, "originator");
            }
            Some("turn_context") => model = text(payload, "model").or(model),
            Some("response_item") => {
                let kind = payload.get("type").and_then(Value::as_str);
                if kind.is_some_and(|k| k.ends_with("_call")) {
                    tools += 1;
                }
            }
            Some("token_usage_record") => {
                let found = text(payload, "response_id").zip(payload.get("usage"));
                match found {
                    Some((id, usage)) => {
                        let used = text(payload, "model").or_else(|| model.clone());
                        records.insert(id.clone(), request(id, usage, used, at));
                    }
                    None => out.lost_lines += 1,
                }
            }
            Some("event_msg")
                if payload.get("type").and_then(Value::as_str) == Some("token_count") =>
            {
                let Some(info) = payload.get("info").filter(|i| !i.is_null()) else {
                    continue;
                };
                window = info
                    .get("model_context_window")
                    .and_then(Value::as_u64)
                    .or(window);
                let now = info
                    .pointer("/total_token_usage/total_tokens")
                    .and_then(Value::as_u64);
                if now != total
                    && let Some(usage) = info.get("last_token_usage")
                {
                    let id = format!("token_count-{}", counted.len());
                    counted.push(request(id, usage, model.clone(), at));
                }
                total = now;
            }
            _ => {}
        }
    }
    out.requests = if records.is_empty() {
        counted
    } else {
        records.into_values().collect()
    };
    for r in &mut out.requests {
        r.context_window = window;
    }
    out.tool_calls = (!out.requests.is_empty()).then_some(tools);
    out
}

fn text(row: &Value, key: &str) -> Option<String> {
    row.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// `input_tokens` already includes the cached ones.
fn request(id: String, usage: &Value, model: Option<String>, at: Option<String>) -> Request {
    let count = |key: &str| usage.get(key).and_then(Value::as_u64);
    Request {
        request_id: id,
        model,
        at,
        input: count("input_tokens").unwrap_or_default(),
        cache_read: count("cached_input_tokens"),
        cache_write: count("cache_write_input_tokens"),
        output: count("output_tokens").unwrap_or_default(),
        ..Request::default()
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/providers/codex/usage.rs"]
mod tests;
