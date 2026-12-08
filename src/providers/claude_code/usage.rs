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
