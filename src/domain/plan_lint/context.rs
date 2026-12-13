//! The `**Context:**` section of a packet: which profile and context sources
//! the task's agent gets, and why.
//!
//! The section is optional, so a packet written before it existed still
//! lints. When present, every entry is `<kind>: <id> — <why>` with `kind` one
//! of `profile`, `include` or `exclude`. `profile: none` records that the
//! task runs without one. An id must exist in the catalog and every entry
//! must say why. Naming a profile changes what the agent sees, never what it
//! may write: write permissions stay with the guard.

use std::collections::BTreeSet;

use super::packet::{Line, lines, section};
use super::{
    CONTEXT_MALFORMED, CONTEXT_UNKNOWN_ID, CONTEXT_WITHOUT_WHY, Finding, PacketSource, finding,
};

/// What a `**Context:**` entry may name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ContextCatalog {
    /// The profiles the hall defines. The implicit `all` is always accepted.
    pub profiles: BTreeSet<String>,
    /// The source ids of the inventory.
    pub sources: BTreeSet<String>,
    /// Dynamic source ids resolved by the action.
    pub resolved: BTreeSet<String>,
}

/// Whether any packet carries a `**Context:**` section.
#[must_use]
pub fn declares_context(packets: &[PacketSource]) -> bool {
    packets
        .iter()
        .any(|p| !section(&lines(&p.text), "Context").is_empty())
}

fn base(id: &str) -> &str {
    id.split_once("#L").map_or(id, |(head, _)| head)
}

/// The reason after the separator. A hyphen or colon only separates when
/// spaced, so `-fast path` keeps its first character.
fn why_of(tail: &str) -> String {
    let tail = tail.trim();
    let rest = if let Some(rest) = tail.strip_prefix(['—', '–']) {
        rest
    } else {
        match tail.strip_prefix(['-', ':']) {
            Some(rest) if rest.is_empty() || rest.starts_with(char::is_whitespace) => rest,
            _ => tail,
        }
    };
    rest.trim().to_owned()
}

fn entry_of(line: &Line<'_>) -> Option<(String, String, String)> {
    let bullet = line
        .text
        .trim_start()
        .strip_prefix("- ")
        .or_else(|| line.text.trim_start().strip_prefix("* "))?;
    let (kind, rest) = bullet.split_once(':')?;
    let rest = rest.trim();
    let (id, tail) = match rest.strip_prefix('`') {
        Some(inner) => inner.split_once('`').unwrap_or((inner, "")),
        None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
    };
    if id.trim().is_empty() {
        return None;
    }
    Some((
        kind.trim().to_ascii_lowercase(),
        id.trim().to_owned(),
        why_of(tail),
    ))
}

/// Prefixes resolved outside the static inventory.
pub fn dynamic_prefix(id: &str) -> Option<&str> {
    id.split_once(':')
        .map(|(prefix, _)| prefix)
        .filter(|prefix| matches!(*prefix, "instruction" | "memory" | "graph"))
}

/// The planner's existing Context entries.
pub fn context_entries(text: &str) -> Vec<(String, String, String)> {
    section(&lines(text), "Context")
        .iter()
        .skip(1)
        .filter(|line| !line.fenced)
        .filter_map(entry_of)
        .collect()
}

/// Include and exclude IDs that the action may need to resolve.
pub fn context_references(source: &PacketSource) -> Vec<String> {
    context_entries(&source.text)
        .into_iter()
        .filter(|(kind, _, _)| matches!(kind.as_str(), "include" | "exclude"))
        .map(|(_, id, _)| id)
        .collect()
}

/// Every problem in the `**Context:**` sections of `packets`.
#[must_use]
pub fn check(packets: &[PacketSource], catalog: &ContextCatalog) -> Vec<Finding> {
    let mut out = Vec::new();
    let bases: BTreeSet<&str> = catalog.sources.iter().map(|s| base(s)).collect();
    for source in packets {
        let all = lines(&source.text);
        for line in section(&all, "Context").iter().skip(1) {
            if line.fenced || line.text.trim().is_empty() {
                continue;
            }
            let mut found = |code, what: String| {
                out.push(finding(&source.file, line.no, code, what));
            };
            let Some((kind, id, why)) = entry_of(line) else {
                found(
                    CONTEXT_MALFORMED,
                    "a Context entry reads `- <profile|include|exclude>: <id> — <why>`".to_owned(),
                );
                continue;
            };
            let known = match kind.as_str() {
                "profile" => id == "none" || id == "all" || catalog.profiles.contains(&id),
                "include" | "exclude" => {
                    // A range must exist as written; an id without one names
                    // the whole source.
                    catalog.sources.contains(&id)
                        || catalog.resolved.contains(&id)
                        || (!id.contains("#L") && bases.contains(id.as_str()))
                }
                _ => {
                    found(
                        CONTEXT_MALFORMED,
                        format!("`{kind}` is not a Context entry: use profile, include or exclude"),
                    );
                    continue;
                }
            };
            if !known {
                found(
                    CONTEXT_UNKNOWN_ID,
                    match dynamic_prefix(&id).filter(|_| kind != "profile") {
                        Some(prefix) => format!("unknown `{prefix}:` context source `{id}`"),
                        None => format!(
                            "`{id}` is not in the context inventory: check `ivar context inspect --detail`"
                        ),
                    },
                );
            }
            if !why.chars().any(char::is_alphanumeric) {
                found(
                    CONTEXT_WITHOUT_WHY,
                    format!("`{kind}: {id}` gives no reason: write `<id> — <why>`"),
                );
            }
        }
    }
    out
}
