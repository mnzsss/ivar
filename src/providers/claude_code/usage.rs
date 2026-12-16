//! Usage from a Claude Code transcript.

use std::collections::BTreeMap;
use std::io;

use serde_json::Value;

use crate::domain::context::usage::{Declaration, Harness, Parsed, Request};

pub const DECLARATION: Declaration = Declaration {
    harness_version: Harness::ClaudeCode.verified_telemetry_version(),
    fields: &[
        "input",
        "cache_read",
        "cache_write",
        "output",
        "tool_calls",
        "model",
        "cost",
    ],
    coverage: "requests of the transcript and of its subagents, once per requestId; \
               a retry that returned no usage is not seen; latency is deferred",
};

/// Parse one transcript. The lines of one request repeat its usage, so they are
/// counted once per `requestId` while each line adds its own tool calls.
pub fn parse(lines: impl Iterator<Item = io::Result<String>>) -> Parsed {
    let mut out = Parsed::default();
    let mut requests: BTreeMap<(String, String), Request> = BTreeMap::new();
    for line in lines {
        let Some(row) = line
            .ok()
            .and_then(|l| serde_json::from_str::<Value>(&l).ok())
        else {
            out.lost_lines += 1;
            continue;
        };
        if out.harness_version.is_none() {
            out.harness_version = text(&row, "version");
        }
        match row.get("type").and_then(Value::as_str) {
            Some("cost-state") => {
                // A total that misses a model is not the session's cost.
                let partial = row.get("hasUnknownModelCost") == Some(&Value::Bool(true));
                out.reported_cost_usd = (!partial)
                    .then(|| row.get("totalCostUSD").and_then(Value::as_f64))
                    .flatten();
            }
            Some("assistant") => request(&row, &mut requests, &mut out.lost_lines),
            _ => {}
        }
    }
    out.requests = requests.into_values().collect();
    out.tool_calls =
        (!out.requests.is_empty()).then(|| out.requests.iter().filter_map(|r| r.tool_calls).sum());
    out
}

/// The text of the hook output a transcript shows before the main agent's first
/// request: the `hook_*` attachments the harness injected for that request.
/// The caller measures it and drops it; nothing here is stored.
pub fn hook_output_before_first_request(lines: impl Iterator<Item = io::Result<String>>) -> String {
    let mut out = String::new();
    for row in lines
        .map_while(Result::ok)
        .filter_map(|l| serde_json::from_str::<Value>(&l).ok())
    {
        match row.get("type").and_then(Value::as_str) {
            Some("assistant")
                if row.pointer("/message/usage").is_some() && text(&row, "agentId").is_none() =>
            {
                break;
            }
            Some("attachment") => {
                let Some(attachment) = row.get("attachment") else {
                    continue;
                };
                let hook = attachment
                    .get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|kind| kind.starts_with("hook_"));
                if !hook {
                    continue;
                }
                match attachment.get("content") {
                    Some(Value::String(content)) => push_line(&mut out, content),
                    Some(Value::Array(items)) => items
                        .iter()
                        .filter_map(Value::as_str)
                        .for_each(|content| push_line(&mut out, content)),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    out
}

fn push_line(out: &mut String, text: &str) {
    out.push_str(text);
    out.push('\n');
}

fn text(row: &Value, key: &str) -> Option<String> {
    row.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn request(row: &Value, requests: &mut BTreeMap<(String, String), Request>, lost: &mut u64) {
    let Some(message) = row.get("message") else {
        return;
    };
    // A message the harness made up itself carries no usage.
    let Some(usage) = message.get("usage") else {
        return;
    };
    let model = text(message, "model");
    if model.as_deref() == Some("<synthetic>") {
        return;
    }
    let Some(request_id) = text(row, "requestId").or_else(|| text(message, "id")) else {
        *lost += 1;
        return;
    };
    let agent_id = text(row, "agentId").unwrap_or_default();
    let count = |key: &str| usage.get(key).and_then(Value::as_u64);
    let tools = message
        .get("content")
        .and_then(Value::as_array)
        .map_or(0, |blocks| {
            blocks
                .iter()
                .filter(|b| b.get("type").and_then(Value::as_str) == Some("tool_use"))
                .count() as u64
        });
    let entry = requests
        .entry((agent_id.clone(), request_id.clone()))
        .or_insert_with(|| {
            let read = count("cache_read_input_tokens");
            let write = count("cache_creation_input_tokens");
            Request {
                agent_id,
                request_id,
                model,
                at: text(row, "timestamp"),
                input: count("input_tokens").unwrap_or_default()
                    + read.unwrap_or_default()
                    + write.unwrap_or_default(),
                cache_read: read,
                cache_write: write,
                cache_write_1h: usage
                    .pointer("/cache_creation/ephemeral_1h_input_tokens")
                    .and_then(Value::as_u64),
                output: count("output_tokens").unwrap_or_default(),
                tool_calls: Some(0),
                context_window: None,
            }
        });
    entry.tool_calls = entry.tool_calls.map(|n| n + tools);
}

#[cfg(test)]
#[path = "../../../tests/unit/providers/claude_code/usage.rs"]
mod tests;
