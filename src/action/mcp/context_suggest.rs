//! Task context suggestions on the hall's MCP server.

use camino::Utf8Path;
use serde_json::{Value, json};

use crate::action::context::suggest::{SuggestInput, for_layout};
use crate::store::layout::Layout;

pub(crate) const NAME: &str = "context_suggest";

pub(crate) fn definition() -> Value {
    json!({
        "name": NAME,
        "description": "Suggest ranked, costed context for a feature task packet. The planner decides what to put in the packet.",
        "annotations": { "readOnlyHint": true },
        "inputSchema": {
            "type": "object",
            "additionalProperties": false,
            "required": ["feature", "task"],
            "properties": {
                "feature": { "type": "string" },
                "task": { "type": "string", "description": "Task packet filename or stem." }
            }
        }
    })
}

pub(crate) fn call(root: &Utf8Path, args: &Value) -> Result<Value, &'static str> {
    let mut input_args = args.clone();
    if let Some(object) = input_args.as_object_mut() {
        for key in ["max_bytes", "cursor", "fields"] {
            object.remove(key);
        }
    }
    let input: SuggestInput =
        serde_json::from_value(input_args).map_err(|_| "invalid context_suggest arguments")?;
    let report = for_layout(&Layout::at(root.to_owned()), input)
        .map_err(|_| "could not suggest context for the requested feature and task")?;
    serde_json::to_value(report).map_err(|_| "could not encode context suggestions")
}
