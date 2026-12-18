//! A context reorganisation proposal: where knowledge moves, why, and the
//! exact edit that does it.
//!
//! One type serves both layers that produce proposals (the deterministic
//! binary and the semantic skill). Everything here is pure: the caller reads
//! and writes the files. The persisted shape is `schema_version: 1`.

use std::fmt::Write as _;

use serde::{Deserialize, Serialize};

use super::source::content_hash;

/// The version of the persisted proposal file.
pub const SCHEMA_VERSION: u32 = 1;

/// Where proposals that name a repo file live, relative to the hall.
pub const REPO_PREFIX: &str = ".ivar/repos/";

/// Who produced the proposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layer {
    /// The binary, from what it can prove.
    Deterministic,
    /// The `ivar-audit-context-rules` skill, from classification in the user's agent.
    Semantic,
}

/// Where the knowledge is now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    /// Hall-relative path.
    pub path: String,
    /// The inventory source id, when the inventory has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

/// Where it should live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Destination {
    /// Hall-relative path.
    pub path: String,
    /// The inventory source id, when the inventory has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The layer: `policy`, `instruction`, `skill`, `memory`, `automation`,
    /// `config` (`ivar.json`) or `repo_file`.
    pub kind: String,
    /// Whether the destination file exists now.
    pub exists: bool,
}

/// The full content hash of a file the edit reads or replaces.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceHash {
    pub path: String,
    pub sha256: String,
}

/// One proposal, as stored in `.ivar/context/proposals/<id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub schema_version: u32,
    pub id: String,
    pub layer: Layer,
    pub origin: Origin,
    pub destination: Destination,
    pub reason: String,
    /// Finding codes and source ids only, never content.
    pub evidence: Vec<String>,
    /// A unified diff against the hashed files. Absent when not applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edit: Option<String>,
    pub sources: Vec<SourceHash>,
    pub applicable: bool,
    pub created_at: String,
}

/// The id of a proposal: the first 12 hex characters of the sha256 of the
/// canonical JSON of its origin, destination and edit.
#[must_use]
pub fn proposal_id(origin: &Origin, destination: &Destination, edit: Option<&str>) -> String {
    // `serde_json` objects keep their keys sorted, so this is canonical.
    let canonical = serde_json::json!({
        "origin": origin,
        "destination": destination,
        "edit": edit,
    });
    let text = serde_json::to_string(&canonical).unwrap_or_default();
    content_hash(text.as_bytes()).chars().take(12).collect()
}

impl Proposal {
    /// Whether `id` matches the content, so a hand-edited file is noticed.
    #[must_use]
    pub fn id_matches(&self) -> bool {
        self.id == proposal_id(&self.origin, &self.destination, self.edit.as_deref())
    }

    /// Whether any path this proposal names is a repo file.
    #[must_use]
    pub fn touches_repo(&self) -> bool {
        self.destination.path.starts_with(REPO_PREFIX)
            || self.origin.path.starts_with(REPO_PREFIX)
            || self.sources.iter().any(|s| s.path.starts_with(REPO_PREFIX))
    }
}

/// A hall-relative path is relative, has no `..`, and is not empty.
#[must_use]
pub fn is_safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

// ---------------------------------------------------------------------------
// Unified diffs

const CONTEXT: usize = 3;
const NO_NEWLINE: &str = "\\ No newline at end of file";

fn slice<'a>(lines: &'a [&'a str], from: usize, to: usize) -> &'a [&'a str] {
    lines.get(from..to).unwrap_or_default()
}

fn push_line(out: &mut String, prefix: char, line: &str) {
    out.push(prefix);
    out.push_str(line.strip_suffix('\n').unwrap_or(line));
    out.push('\n');
    if !line.ends_with('\n') {
        out.push_str(NO_NEWLINE);
        out.push('\n');
    }
}

/// The unified diff that turns `old` into `new` for `path`, as one hunk; empty
/// when they are equal. `old: None` means the file does not exist yet.
#[must_use]
pub fn unified_diff(path: &str, old: Option<&str>, new: &str) -> String {
    let before: Vec<&str> = old.unwrap_or_default().split_inclusive('\n').collect();
    let after: Vec<&str> = new.split_inclusive('\n').collect();
    if old.is_some() && before == after {
        return String::new();
    }
    let prefix = before
        .iter()
        .zip(&after)
        .take_while(|(a, b)| a == b)
        .count();
    let max_suffix = before.len().min(after.len()) - prefix;
    let suffix = before
        .iter()
        .rev()
        .zip(after.iter().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    let lead = prefix.min(CONTEXT);
    let trail = suffix.min(CONTEXT);
    let from = prefix - lead;
    let old_end = before.len() - suffix + trail;
    let new_end = after.len() - suffix + trail;
    let old_len = old_end - from;
    let new_len = new_end - from;
    let start = |len: usize| if len == 0 { from } else { from + 1 };
    let mut out = String::new();
    if old.is_some() {
        let _ = writeln!(out, "--- a/{path}");
    } else {
        out.push_str("--- /dev/null\n");
    }
    let _ = writeln!(out, "+++ b/{path}");
    let _ = writeln!(
        out,
        "@@ -{},{old_len} +{},{new_len} @@",
        start(old_len),
        start(new_len)
    );
    for line in slice(&before, from, prefix) {
        push_line(&mut out, ' ', line);
    }
    for line in slice(&before, prefix, before.len() - suffix) {
        push_line(&mut out, '-', line);
    }
    for line in slice(&after, prefix, after.len() - suffix) {
        push_line(&mut out, '+', line);
    }
    for line in slice(&before, before.len() - suffix, old_end) {
        push_line(&mut out, ' ', line);
    }
    out
}

/// One file of a parsed diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePatch {
    pub path: String,
    /// `--- /dev/null`: the file is created.
    pub creates: bool,
    hunks: Vec<Hunk>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Hunk {
    old_start: usize,
    old_len: usize,
    new_len: usize,
    lines: Vec<(char, String)>,
}

fn parse_range(text: &str) -> Option<(usize, usize)> {
    let text = text.trim_start_matches(['-', '+']);
    match text.split_once(',') {
        Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
        None => Some((text.parse().ok()?, 1)),
    }
}

/// Parse a unified diff into one patch per file.
///
/// # Errors
///
/// Why the text is not a diff this module can apply: a deletion, a rename or
/// a malformed hunk.
pub fn parse_diff(diff: &str) -> Result<Vec<FilePatch>, String> {
    let lines: Vec<&str> = diff.lines().collect();
    let mut patches = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let Some(old_name) = lines.get(i).and_then(|l| l.strip_prefix("--- ")) else {
            return Err(format!("line {} is not a `--- ` file header", i + 1));
        };
        let Some(new_name) = lines.get(i + 1).and_then(|l| l.strip_prefix("+++ ")) else {
            return Err(format!("line {} is not a `+++ ` file header", i + 2));
        };
        if new_name == "/dev/null" {
            return Err("an edit may not delete a file".to_owned());
        }
        let path = new_name
            .strip_prefix("b/")
            .ok_or_else(|| format!("`{new_name}` is not a `b/<path>` name"))?
            .to_owned();
        let creates = old_name == "/dev/null";
        if !creates && old_name.strip_prefix("a/") != Some(path.as_str()) {
            return Err(format!(
                "`{old_name}` and `{new_name}` name different files"
            ));
        }
        i += 2;
        let mut hunks = Vec::new();
        while let Some(header) = lines.get(i).and_then(|l| l.strip_prefix("@@ ")) {
            let spec = header.split(" @@").next().unwrap_or_default();
            let (old, new) = spec
                .split_once(' ')
                .ok_or_else(|| format!("line {} is not a hunk header", i + 1))?;
            let (old_start, old_len) =
                parse_range(old).ok_or_else(|| format!("bad hunk header on line {}", i + 1))?;
            let (_, new_len) =
                parse_range(new).ok_or_else(|| format!("bad hunk header on line {}", i + 1))?;
            i += 1;
            let (mut seen_old, mut seen_new) = (0, 0);
            let mut body: Vec<(char, String)> = Vec::new();
            while seen_old < old_len || seen_new < new_len {
                let line = lines
                    .get(i)
                    .ok_or_else(|| "a hunk ends before its line counts".to_owned())?;
                if *line == NO_NEWLINE {
                    // The marker says the previous line has no newline.
                    if let Some(last) = body.last_mut() {
                        last.1.push('\u{0}');
                    }
                    i += 1;
                    continue;
                }
                let mut chars = line.chars();
                let tag = chars.next().unwrap_or(' ');
                let text = chars.as_str().to_owned();
                match tag {
                    ' ' => {
                        seen_old += 1;
                        seen_new += 1;
                    }
                    '-' => seen_old += 1,
                    '+' => seen_new += 1,
                    _ => return Err(format!("line {} is not a hunk line", i + 1)),
                }
                body.push((tag, text));
                i += 1;
            }
            while lines.get(i) == Some(&NO_NEWLINE) {
                if let Some(last) = body.last_mut() {
                    last.1.push('\u{0}');
                }
                i += 1;
            }
            hunks.push(Hunk {
                old_start,
                old_len,
                new_len,
                lines: body,
            });
        }
        if hunks.is_empty() {
            return Err(format!("`{path}` has no hunk"));
        }
        patches.push(FilePatch {
            path,
            creates,
            hunks,
        });
    }
    if patches.is_empty() {
        return Err("the edit holds no file".to_owned());
    }
    Ok(patches)
}

/// Apply `patch` to `old`. Every context and removed line must match exactly.
///
/// # Errors
///
/// Why the hunks do not fit the text.
pub fn apply_patch(old: &str, patch: &FilePatch) -> Result<String, String> {
    let original: Vec<&str> = old.split_inclusive('\n').collect();
    let mut out = String::new();
    let mut cursor = 0;
    for hunk in &patch.hunks {
        let start = if hunk.old_len == 0 {
            hunk.old_start
        } else {
            hunk.old_start.saturating_sub(1)
        };
        if start < cursor || start > original.len() {
            return Err(format!("a hunk of `{}` is out of order", patch.path));
        }
        for line in slice(&original, cursor, start) {
            out.push_str(line);
        }
        let mut at = start;
        let (mut old_seen, mut new_seen) = (0, 0);
        for (tag, raw) in &hunk.lines {
            let (text, no_newline) = match raw.strip_suffix('\u{0}') {
                Some(text) => (text, true),
                None => (raw.as_str(), false),
            };
            let line = if no_newline {
                text.to_owned()
            } else {
                format!("{text}\n")
            };
            match tag {
                ' ' | '-' => {
                    if original.get(at) != Some(&line.as_str()) {
                        return Err(format!(
                            "`{}` no longer matches the edit at line {}",
                            patch.path,
                            at + 1
                        ));
                    }
                    at += 1;
                    old_seen += 1;
                    if *tag == ' ' {
                        out.push_str(&line);
                        new_seen += 1;
                    }
                }
                _ => {
                    out.push_str(&line);
                    new_seen += 1;
                }
            }
        }
        if old_seen != hunk.old_len || new_seen != hunk.new_len {
            return Err(format!("a hunk of `{}` has wrong line counts", patch.path));
        }
        cursor = at;
    }
    for line in slice(&original, cursor, original.len()) {
        out.push_str(line);
    }
    Ok(out)
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/context/proposal.rs"]
mod tests;
