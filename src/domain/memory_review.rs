//! A feature's memory review, computed from its Observations: the pages it
//! wrote, the gaps, and the durable pages its diff may have made stale.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::memory_page::PageKind;

const MEMORY_DIR: &str = "docs/memory/";
const WRITE_IMPORTANCE: u8 = 4;
const FAILURE_IMPORTANCE: u8 = 6;
/// The `source_event` of a fact built from a `memory_usage` row: a query the
/// MCP server or the CLI answered, which no provider hook captured.
pub const USAGE_EVENT: &str = "memory.usage";
const WRITE_KEYS: [&str; 3] = ["file_path", "filePath", "path"];
const PATCH_FILE_HEADERS: [&str; 2] = ["*** Add File: ", "*** Update File: "];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservationFact {
    pub source_event: String,
    pub occurred_at: String,
    pub importance: u8,
    pub body: Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PageAction {
    Written,
    Patched,
    Deleted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WriteSource {
    Tool,
    Capture,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WrittenPage {
    pub path: String,
    pub kind: String,
    pub action: PageAction,
    pub source: WriteSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GapKind {
    Gotcha,
    Update,
    AnalysisWithoutQuery,
}

impl GapKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gotcha => "gotcha",
            Self::Update => "update",
            Self::AnalysisWithoutQuery => "analysis_without_query",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gap {
    pub kind: GapKind,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "reason", rename_all = "snake_case")]
pub enum StaleReason {
    ChangedFile {
        repo: String,
        path: String,
    },
    BrokenAnchor {
        repo: String,
        path: String,
        symbol: Option<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StalePage {
    pub path: String,
    pub reasons: Vec<StaleReason>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Updated,
    StillValid,
}

fn page_target(rel: &str) -> Option<(String, String)> {
    let (kind, file) = rel.strip_prefix(MEMORY_DIR)?.split_once('/')?;
    let kind = PageKind::parse(kind).filter(|kind| kind.is_durable())?;
    (!file.contains('/') && file.ends_with(".md"))
        .then(|| (rel.to_owned(), kind.as_str().to_owned()))
}

fn is_update_page(rel: &str) -> bool {
    page_target(rel).is_some_and(|(_, kind)| kind == PageKind::Update.as_str())
}

#[must_use]
pub fn is_durable_page(rel: &str) -> bool {
    page_target(rel).is_some()
}

fn hall_relative<'a>(path: &'a str, hall_root: &str) -> Option<&'a str> {
    if std::path::Path::new(path).is_relative() {
        return Some(path);
    }
    path.strip_prefix(hall_root.trim_end_matches('/'))?
        .strip_prefix('/')
}

#[must_use]
pub fn memory_page_target(tool_input: &Value, hall_root: &str) -> Option<(String, String)> {
    if let Some(path) = WRITE_KEYS
        .iter()
        .find_map(|key| tool_input.get(*key)?.as_str())
    {
        return page_target(hall_relative(path, hall_root)?);
    }
    // Codex edits through `apply_patch`, whose `command` is the patch text.
    tool_input
        .get("command")?
        .as_str()?
        .lines()
        .filter_map(|line| {
            PATCH_FILE_HEADERS
                .iter()
                .find_map(|header| line.strip_prefix(header))
        })
        .find_map(|path| page_target(hall_relative(path.trim(), hall_root)?))
}

/// A body cut by the sanitize limit is no longer JSON; the page path is
/// still read when it survived the cut.
fn captured_target(body: &Value, hall_root: &str) -> Option<(String, String)> {
    if let Value::String(raw) = body {
        let absolute = format!("{}/{MEMORY_DIR}", hall_root.trim_end_matches('/'));
        let relative = format!("\":\"{MEMORY_DIR}");
        let start = [absolute, relative].iter().find_map(|prefix| {
            Some(raw.find(prefix.as_str())? + prefix.len() - MEMORY_DIR.len())
        })?;
        let rel: String = raw
            .get(start..)?
            .chars()
            .take_while(|c| !matches!(c, '"' | '\\' | '\'' | ' ' | '\n'))
            .collect();
        return page_target(&rel);
    }
    memory_page_target(body.get("input")?, hall_root)
}

fn tool_write(body: &Value) -> Option<WrittenPage> {
    let action = match body.get("action")?.as_str()? {
        "written" => PageAction::Written,
        "patched" => PageAction::Patched,
        "deleted" => PageAction::Deleted,
        _ => return None,
    };
    Some(WrittenPage {
        path: body.get("path")?.as_str()?.to_owned(),
        kind: body.get("kind")?.as_str()?.to_owned(),
        action,
        source: WriteSource::Tool,
    })
}

#[must_use]
pub fn written_pages(facts: &[ObservationFact], hall_root: &str) -> Vec<WrittenPage> {
    let mut pages: BTreeMap<String, WrittenPage> = BTreeMap::new();
    for fact in facts {
        let page = match fact.source_event.as_str() {
            "memory.page_written" => tool_write(&fact.body),
            "session.tool" if fact.importance == WRITE_IMPORTANCE => {
                captured_target(&fact.body, hall_root).map(|(path, kind)| WrittenPage {
                    path,
                    kind,
                    action: PageAction::Written,
                    source: WriteSource::Capture,
                })
            }
            _ => None,
        };
        let Some(page) = page else { continue };
        pages.insert(page.path.clone(), page);
    }
    pages.into_values().collect()
}

/// Whether the feature's delivery has begun: a push that went through, a
/// pull request, a landing that merged or pushed, or a close as `delivered`.
/// From then on the `update` page it wrote belongs to the delivery record.
#[must_use]
pub fn is_delivered(facts: &[ObservationFact]) -> bool {
    // A body cut by the sanitize limit is no longer JSON: the event happened.
    let flag = |fact: &ObservationFact, key: &str| match &fact.body {
        Value::Object(fields) => fields.get(key).and_then(Value::as_bool).unwrap_or(false),
        _ => true,
    };
    facts.iter().any(|fact| match fact.source_event.as_str() {
        "delivery.pushed" => flag(fact, "ok"),
        "delivery.pr" => true,
        "delivery.landed" => flag(fact, "merged") || flag(fact, "pushed"),
        "delivery.closed" => match &fact.body {
            Value::Object(fields) => {
                fields.get("outcome").and_then(Value::as_str) == Some("delivered")
            }
            _ => true,
        },
        _ => false,
    })
}

fn command(body: &Value) -> Option<&str> {
    body.get("input")?.get("command")?.as_str()
}

fn is_memory_query(body: &Value) -> bool {
    body.get("tool")
        .and_then(Value::as_str)
        .is_some_and(|tool| tool.ends_with("memory_query"))
        || command(body).is_some_and(|command| command.contains("ivar memory query"))
}

/// When a captured tool call approved the feature's Analysis, if one was.
#[must_use]
pub fn analysis_approved_at<'a>(facts: &'a [ObservationFact], feature: &str) -> Option<&'a str> {
    let approval = format!("ivar plan approve {feature} analysis");
    facts
        .iter()
        .filter(|fact| fact.source_event == "session.tool")
        .find(|fact| command(&fact.body).is_some_and(|command| command.contains(&approval)))
        .map(|fact| fact.occurred_at.as_str())
}

#[must_use]
pub fn queried_before_approval(facts: &[ObservationFact], feature: &str) -> bool {
    let approved_at = analysis_approved_at(facts, feature);
    let captured = facts
        .iter()
        .filter(|fact| fact.source_event == "session.tool")
        .filter(|fact| is_memory_query(&fact.body));
    let served = facts.iter().filter(|fact| fact.source_event == USAGE_EVENT);
    captured
        .chain(served)
        .any(|fact| approved_at.is_none_or(|at| fact.occurred_at.as_str() < at))
}

#[must_use]
pub fn gaps(
    facts: &[ObservationFact],
    written: &[WrittenPage],
    feature: &str,
    analysis_approved: bool,
) -> Vec<Gap> {
    let kept = |kind: &str| {
        written
            .iter()
            .any(|page| page.kind == kind && page.action != PageAction::Deleted)
    };
    let failures = facts
        .iter()
        .filter(|fact| fact.source_event == "session.tool" && fact.importance >= FAILURE_IMPORTANCE)
        .count();
    let mut gaps = Vec::new();
    if failures > 0 && !kept("gotcha") {
        gaps.push(Gap {
            kind: GapKind::Gotcha,
            detail: format!(
                "{failures} tool call(s) failed and no gotcha page was written in `{feature}`"
            ),
        });
    }
    if !kept("update") {
        gaps.push(Gap {
            kind: GapKind::Update,
            detail: format!("no update page was written in `{feature}`"),
        });
    }
    if analysis_approved && !queried_before_approval(facts, feature) {
        gaps.push(Gap {
            kind: GapKind::AnalysisWithoutQuery,
            detail: format!(
                "the analysis of `{feature}` was approved without a memory_query in its sessions"
            ),
        });
    }
    gaps
}

/// What a memory server with no session wrote and asked without naming a
/// feature, inside the feature's window. It may belong to another feature
/// running in the same hall, so it is reported beside `written`, never in it,
/// and it never closes a gap.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unattributed {
    pub written: Vec<WrittenPage>,
    /// `memory_query` calls, from the feature's start until now.
    pub queries: usize,
}

impl Unattributed {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.written.is_empty() && self.queries == 0
    }
}

/// Notes on the gaps `unattributed` may explain. A gap stays: the calls might
/// be another feature's. `queries_before_approval` is the share of
/// `unattributed.queries` that preceded the Analysis approval.
pub fn explain_gaps(gaps: &mut [Gap], unattributed: &Unattributed, queries_before_approval: usize) {
    let pages = |kind: PageKind| {
        unattributed
            .written
            .iter()
            .filter(|page| page.kind == kind.as_str() && page.action != PageAction::Deleted)
            .count()
    };
    for gap in gaps {
        let (count, what) = match gap.kind {
            GapKind::Gotcha => (pages(PageKind::Gotcha), "gotcha page write(s)"),
            GapKind::Update => (pages(PageKind::Update), "update page write(s)"),
            GapKind::AnalysisWithoutQuery => (queries_before_approval, "memory_query call(s)"),
        };
        if count > 0 {
            gap.detail = format!(
                "{}; {count} unattributed {what} in the feature's window do not count: pass `feature` to attribute them",
                gap.detail
            );
        }
    }
}

/// The durable pages a feature's diff may have made stale, and the broken
/// anchors it did not cause.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Staleness {
    /// Pages the diff touched: each needs a verdict.
    pub stale: Vec<StalePage>,
    /// Pages whose anchors were already broken and whose file the diff left
    /// alone. Informational: no verdict, no block.
    pub preexisting: Vec<StalePage>,
}

/// `changed` are the pages anchored to a file the diff touched, and
/// `changed_files` the `(repo, path)` pairs of the diff. A broken anchor is
/// stale only when its file is in the diff (deleted, renamed, or a symbol
/// removed); any other is pre-existing. Pages the feature wrote are skipped, and
/// so are the records of a past delivery, which new code cannot make wrong: the
/// `update` pages and `follow_ups`, the decisions tagged `follow-ups`.
#[must_use]
pub fn stale_pages(
    changed: &[(String, String, String)],
    changed_files: &[(String, String)],
    broken: &[(String, String, String, Option<String>)],
    written: &[WrittenPage],
    follow_ups: &BTreeSet<String>,
) -> Staleness {
    let mut stale: BTreeMap<&str, Vec<StaleReason>> = BTreeMap::new();
    let mut preexisting: BTreeMap<&str, Vec<StaleReason>> = BTreeMap::new();
    for (page, repo, path) in changed {
        stale
            .entry(page.as_str())
            .or_default()
            .push(StaleReason::ChangedFile {
                repo: repo.clone(),
                path: path.clone(),
            });
    }
    for (page, repo, path, symbol) in broken {
        let reason = StaleReason::BrokenAnchor {
            repo: repo.clone(),
            path: path.clone(),
            symbol: symbol.clone(),
        };
        let in_diff = changed_files
            .iter()
            .any(|(changed_repo, changed_path)| changed_repo == repo && changed_path == path);
        let group = if in_diff {
            &mut stale
        } else {
            &mut preexisting
        };
        group.entry(page.as_str()).or_default().push(reason);
    }
    preexisting.retain(|page, _| !stale.contains_key(page));
    let pages = |group: BTreeMap<&str, Vec<StaleReason>>| -> Vec<StalePage> {
        group
            .into_iter()
            .filter(|(path, _)| !is_update_page(path) && !follow_ups.contains(*path))
            .filter(|(path, _)| !written.iter().any(|page| page.path == *path))
            .map(|(path, reasons)| StalePage {
                path: path.to_owned(),
                reasons,
            })
            .collect()
    };
    Staleness {
        stale: pages(stale),
        preexisting: pages(preexisting),
    }
}

#[must_use]
pub fn missing_verdicts(stale: &[StalePage], verdicts: &[(String, Verdict)]) -> Vec<String> {
    stale
        .iter()
        .filter(|page| !verdicts.iter().any(|(path, _)| *path == page.path))
        .map(|page| page.path.clone())
        .collect()
}

#[cfg(test)]
#[path = "../../tests/unit/domain/memory_review.rs"]
mod tests;
