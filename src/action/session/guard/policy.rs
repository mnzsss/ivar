//! The content check for explicit `ivar:policy` blocks.
//!
//! The path decision (`decide`) says whether a file may be written at all;
//! this one says whether the edit touches a policy block in a file that has
//! one. Only the file-edit tool calls the guard receives are inspected: shell
//! commands are not (see `docs/reference/limitations-delivery.md`). Every
//! failure to read or parse allows, like the rest of the guard's content
//! checks: the path layer already ran.

use camino::{Utf8Path, Utf8PathBuf};

use super::target::resolve_target;
use crate::domain::context::policy::{self, FilePatch, PolicyBlock};
use crate::domain::guard::ToolRequest;

const OLD_KEYS: [&str; 4] = ["old_string", "oldString", "old_text", "oldText"];
const NEW_KEYS: [&str; 4] = ["new_string", "newString", "new_text", "newText"];
const PATCH_KEYS: [&str; 4] = ["command", "input", "patch", "diff"];

fn normalised(tool: &str) -> String {
    tool.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn read(path: &Utf8Path) -> Option<String> {
    crate::infra::fs::read_text(path).ok().flatten()
}

fn denial(path: &Utf8Path, block: &PolicyBlock) -> String {
    format!(
        "`{path}` {} is an `ivar:policy` block and is read-only for agents; edit around it, \
         or ask the user to change it by hand",
        block.lines
    )
}

/// The denial reason when this write tool call changes an explicit policy
/// block, or `None`.
pub(super) fn check(
    req: &ToolRequest,
    cwd: Option<&Utf8Path>,
    targets: &[Utf8PathBuf],
) -> Option<String> {
    if !req.writes {
        return None;
    }
    match normalised(&req.tool).as_str() {
        "edit" | "multiedit" | "patch" | "applypatch" => {
            if let Some(patch) = patch_text(&req.input) {
                return check_patch(patch, cwd);
            }
            let path = targets.first()?;
            let content = read(path)?;
            if new_strings(&req.input)
                .iter()
                .any(|s| policy::mentions_policy_marker(s))
                && policy::has_policy(&content)
            {
                let block = policy::scan(&content).policy.into_iter().next()?;
                return Some(denial(path, &block));
            }
            let olds = old_strings(&req.input);
            let refs: Vec<&str> = olds.iter().map(String::as_str).collect();
            policy::edit_hits_policy(&content, &refs).map(|b| denial(path, &b))
        }
        "write" => {
            let path = targets.first()?;
            let new = req
                .input
                .get("content")
                .and_then(serde_json::Value::as_str)?;
            let existing = read(path)?;
            policy::write_drops_policy(&existing, new).map(|b| denial(path, &b))
        }
        _ => None,
    }
}

fn old_strings(input: &serde_json::Value) -> Vec<String> {
    strings_for(input, &OLD_KEYS)
}

/// Replacement texts of an edit call; they must not insert or remove markers.
fn new_strings(input: &serde_json::Value) -> Vec<String> {
    strings_for(input, &NEW_KEYS)
}

fn strings_for(input: &serde_json::Value, keys: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut take = |v: &serde_json::Value| {
        for key in keys {
            if let Some(s) = v.get(key).and_then(serde_json::Value::as_str) {
                out.push(s.to_owned());
            }
        }
    };
    take(input);
    if let Some(edits) = input.get("edits").and_then(serde_json::Value::as_array) {
        edits.iter().for_each(&mut take);
    }
    out
}

/// The text of an `apply_patch` call, if this input carries one.
fn patch_text(input: &serde_json::Value) -> Option<&str> {
    let text = match input {
        serde_json::Value::String(text) => Some(text.as_str()),
        other => PATCH_KEYS
            .iter()
            .find_map(|key| other.get(key).and_then(serde_json::Value::as_str)),
    }?;
    (text.contains("*** Update File:")
        || text.contains("*** Delete File:")
        || text.contains("*** Add File:"))
    .then_some(text)
}

fn check_patch(text: &str, cwd: Option<&Utf8Path>) -> Option<String> {
    for FilePatch { path, op } in policy::parse_patch(text) {
        let Some(resolved) = resolve_target(cwd, Utf8Path::new(&path)) else {
            continue;
        };
        let Some(existing) = read(&resolved) else {
            continue;
        };
        let file = FilePatch { path, op };
        if let Some(block) = policy::patch_hits_policy(&existing, &file) {
            return Some(denial(&resolved, &block));
        }
    }
    None
}
