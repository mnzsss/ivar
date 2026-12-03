//! How many rows a list tool returns.

use serde_json::Value;

/// The `limit` argument of a list tool: `default` when it is missing or not a
/// whole number, and never more than `max`.
#[must_use]
pub fn list_limit(args: &Value, default: usize, max: usize) -> usize {
    args.get("limit")
        .and_then(Value::as_u64)
        .map_or(default, |n| usize::try_from(n).unwrap_or(usize::MAX))
        .min(max)
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/coordination_limit.rs"]
mod tests;
