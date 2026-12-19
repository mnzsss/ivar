//! The semantic findings the user's own agent raises behind
//! `ivar doctor --semantic`: what it may say, what ivar accepts, and what is
//! cached.
//!
//! Everything here is pure. The agent's response is untrusted text: it is
//! parsed, every id in it is checked against the sources that were sent, and
//! what does not hold is dropped. A finding is a *hypothesis* (it always
//! carries a confidence and is never above a warning), and no proposal built
//! from a response can edit a policy region or a decision page.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use serde::Deserialize;

use super::proposal::{
    self, Destination, Layer, Origin, Proposal, SourceHash, is_safe_relative, proposal_id,
};
use crate::domain::finding::Confidence;

pub use super::semantic_cache::{
    Cache, Cached, Progress, Turns, analysed, cache_key, coverage, outlives,
};

/// The version of the agent's response.
pub const SCHEMA_VERSION: u32 = 1;

/// The version of the cache file. An older one counts as empty.
pub const CACHE_SCHEMA_VERSION: u32 = 3;

/// The three codes a semantic run may raise.
pub const CODES: [&str; 8] = [
    "context.conflict",
    "context.scope_too_broad",
    "context.stale_semantic",
    "context.skill_generic",
    "context.skill_ambiguous",
    "context.skill_hidden_task",
    "context.skill_description",
    "context.skill_overlap",
];

/// Where decision pages live. A proposal never edits or deletes one: a
/// superseded decision stays as history.
pub const DECISION_PREFIX: &str = "docs/memory/decision/";

/// The most proposals one response may add.
const MAX_PROPOSALS: usize = 20;
/// The longest `reason` a stored proposal keeps, in characters.
const MAX_REASON: usize = 400;

/// What the destination of a proposal may be.
const KINDS: [&str; 6] = [
    "policy",
    "instruction",
    "skill",
    "memory",
    "automation",
    "repo_file",
];

/// One source the agent was given: a candidate, or a policy region it reads
/// and may cite but whose text no proposal may change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    /// The full sha256 of what was sent.
    pub hash: String,
    pub policy: bool,
}

/// The response of the `ivar-audit-context-rules` skill, as the agent printed it.
#[derive(Debug, Deserialize)]
pub struct Response {
    pub schema_version: u32,
    #[serde(default)]
    pub findings: Vec<RawFinding>,
    /// Read one by one in [`validate`], so one the agent shaped wrong is
    /// dropped instead of losing the whole response.
    #[serde(default)]
    pub proposals: Vec<serde_json::Value>,
}

#[derive(Debug, Deserialize)]
pub struct RawFinding {
    pub code: String,
    #[serde(default)]
    pub source_ids: Vec<String>,
    #[serde(default)]
    pub confidence: Option<String>,
    #[serde(default)]
    pub action: String,
}

/// Source id to the byte its piece starts at, for the sources of a finding or
/// proposal raised on a later piece. One not named was read from its start.
pub type Pieces = BTreeMap<String, usize>;

/// Source id to the bytes of its text a run sends.
pub type Batch = BTreeMap<String, Range<usize>>;

/// The pieces of `ids` that `batch` reads from further than the start.
#[must_use]
pub fn pieces_of<'a>(ids: impl IntoIterator<Item = &'a String>, batch: &Batch) -> Pieces {
    ids.into_iter()
        .filter_map(|id| batch.get_key_value(id))
        .filter(|(_, sent)| sent.start > 0)
        .map(|(id, sent)| (id.clone(), sent.start))
        .collect()
}

/// A finding that passed every check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    pub code: &'static str,
    pub source_ids: Vec<String>,
    pub confidence: Confidence,
    /// The agent's advice, one line. Never cached.
    pub action: String,
    /// Set by the caller: a response does not say where its pieces began.
    pub pieces: Pieces,
}

/// What of a response ivar kept.
#[derive(Debug, Default)]
pub struct Validated {
    pub findings: Vec<Accepted>,
    pub proposals: Vec<Proposal>,
    /// Findings and proposals dropped for failing a check.
    pub dropped: usize,
}

/// Why a response is not usable at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Malformed {
    NoJson,
    Schema(u32),
    Shape,
}

impl std::fmt::Display for Malformed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoJson => f.write_str("the response holds no JSON object"),
            Self::Schema(found) => write!(
                f,
                "the response has schema_version {found}, and ivar reads {SCHEMA_VERSION}"
            ),
            Self::Shape => f.write_str("the response is not a schema_version 1 response"),
        }
    }
}

/// Read the response out of the agent's final message: the whole text, a
/// fenced block, or the outermost braces.
///
/// # Errors
///
/// When no JSON object parses, or it is not a version 1 response.
pub fn parse(output: &str) -> Result<Response, Malformed> {
    let text = output.trim();
    let mut candidates = vec![text];
    if let Some(inner) = fenced(text) {
        candidates.push(inner);
    }
    if let (Some(start), Some(end)) = (text.find('{'), text.rfind('}'))
        && start < end
        && let Some(slice) = text.get(start..=end)
    {
        candidates.push(slice);
    }
    let mut objects = candidates
        .into_iter()
        .filter_map(|c| serde_json::from_str::<serde_json::Value>(c).ok())
        .filter(serde_json::Value::is_object);
    let value = objects.next().ok_or(Malformed::NoJson)?;
    let version = value
        .get("schema_version")
        .and_then(serde_json::Value::as_u64)
        .ok_or(Malformed::Shape)?;
    if version != u64::from(SCHEMA_VERSION) {
        return Err(Malformed::Schema(
            u32::try_from(version).unwrap_or(u32::MAX),
        ));
    }
    serde_json::from_value(value).map_err(|_| Malformed::Shape)
}

/// The text of the first fenced block of `text`.
fn fenced(text: &str) -> Option<&str> {
    let start = text.find("```")?;
    let rest = text.get(start + 3..)?;
    let body = rest.get(rest.find('\n')? + 1..)?;
    body.get(..body.find("```")?)
}

/// Keep what holds in `response`, given the sources that were sent.
///
/// `conflict` and `stale_semantic` need two distinct resolvable sources and
/// `scope_too_broad` one that is not a policy region; the first of a
/// `stale_semantic` is the superseded one and is never policy. A finding with
/// no valid confidence is dropped: a hypothesis without one is a claim.
#[must_use]
pub fn validate(response: Response, known: &BTreeMap<String, Known>, now: &str) -> Validated {
    let mut out = Validated::default();
    let mut seen = BTreeSet::new();
    for raw in response.findings {
        match accept(raw, known) {
            Some(found) if seen.insert((found.code, found.source_ids.clone())) => {
                out.findings.push(found);
            }
            Some(_) => {}
            None => out.dropped += 1,
        }
    }
    out.findings
        .sort_by(|a, b| (a.code, &a.source_ids).cmp(&(b.code, &b.source_ids)));
    for candidate in response.proposals.into_iter().take(MAX_PROPOSALS) {
        match read_proposal(candidate).and_then(|p| normalise(p, known, now)) {
            Some(p) => out.proposals.push(p),
            None => out.dropped += 1,
        }
    }
    out.proposals.sort_by(|a, b| a.id.cmp(&b.id));
    out.proposals.dedup_by(|a, b| a.id == b.id);
    out
}

fn accept(raw: RawFinding, known: &BTreeMap<String, Known>) -> Option<Accepted> {
    let code = CODES.into_iter().find(|c| *c == raw.code)?;
    let confidence = match raw.confidence.as_deref()?.trim() {
        "low" => Confidence::Low,
        "medium" => Confidence::Medium,
        "high" => Confidence::High,
        _ => return None,
    };
    let skill_code = code.starts_with("context.skill_");
    if skill_code
        && raw
            .source_ids
            .iter()
            .any(|id| !known.contains_key(id) || !id.starts_with("skill:"))
    {
        return None;
    }
    let mut ids: Vec<String> = Vec::new();
    for id in raw.source_ids {
        if known.contains_key(&id) && !ids.contains(&id) {
            ids.push(id);
        }
    }
    let policy = |id: &String| known.get(id).is_some_and(|k| k.policy);
    match code {
        "context.skill_ambiguous" | "context.skill_overlap" => {
            if ids.len() != 2 || ids.iter().any(&policy) {
                return None;
            }
            ids.sort();
        }
        "context.skill_generic" | "context.skill_hidden_task" | "context.skill_description" => {
            if ids.len() != 1 || policy(ids.first()?) {
                return None;
            }
        }
        "context.conflict" => {
            if ids.len() < 2 {
                return None;
            }
            ids.sort();
        }
        "context.stale_semantic" => {
            if ids.len() < 2 || policy(ids.first()?) {
                return None;
            }
        }
        _ => {
            // Only the first source is what is said to be too broad.
            ids.truncate(1);
            if ids.is_empty() || policy(ids.first()?) {
                return None;
            }
        }
    }
    Some(Accepted {
        code,
        source_ids: ids,
        confidence,
        action: one_line(&raw.action, MAX_REASON),
        pieces: Pieces::new(),
    })
}

/// `text` as one line of at most `max` characters.
fn one_line(text: &str, max: usize) -> String {
    let joined = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() <= max {
        return joined;
    }
    let mut cut: String = joined.chars().take(max.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// A proposal from its JSON, filling in what ivar sets itself (`id`, `layer`,
/// `applicable`, `created_at`, `sources`) and flattening `evidence` written
/// as an object of lists into one list of ids.
fn read_proposal(mut value: serde_json::Value) -> Option<Proposal> {
    use serde_json::{Value, json};
    let object = value.as_object_mut()?;
    for (key, default) in [
        ("id", json!("")),
        ("layer", json!("semantic")),
        ("applicable", json!(false)),
        ("created_at", json!("")),
        ("sources", json!([])),
    ] {
        object.entry(key).or_insert(default);
    }
    if let Some(Value::Object(groups)) = object.get("evidence") {
        let flat: Vec<Value> = groups
            .values()
            .flat_map(|group| match group {
                Value::Array(items) => items.clone(),
                other => vec![other.clone()],
            })
            .filter(Value::is_string)
            .collect();
        object.insert("evidence".to_owned(), Value::Array(flat));
    }
    serde_json::from_value(value).ok()
}

/// Paths a semantic proposal never edits: decision pages and the file that
/// holds the policy region.
fn protected_path(path: &str) -> bool {
    path.starts_with(DECISION_PREFIX) || path == "HALL.md"
}

/// A proposal from the response, as the one type it must be: layer
/// `semantic`, an id ivar computed, paths inside the hall, and no edit where
/// an edit is never allowed.
fn normalise(mut p: Proposal, known: &BTreeMap<String, Known>, now: &str) -> Option<Proposal> {
    if p.schema_version != proposal::SCHEMA_VERSION
        || !KINDS.contains(&p.destination.kind.as_str())
        || !is_safe_relative(&p.origin.path)
        || !is_safe_relative(&p.destination.path)
    {
        return None;
    }
    // With no source there is nothing to tell the next run whether it still
    // holds, so it is refused like one that names a source never sent.
    let ids = [&p.origin.source, &p.destination.source];
    let ids: Vec<&String> = ids.into_iter().flatten().collect();
    if ids.is_empty() || !ids.iter().all(|id| known.contains_key(*id)) {
        return None;
    }
    let names_policy = ids
        .iter()
        .any(|id| known.get(*id).is_some_and(|k| k.policy));
    let names_decision = p.origin.path.starts_with(DECISION_PREFIX)
        || p.destination.path.starts_with(DECISION_PREFIX);
    let targets_ok = p.edit.as_deref().is_some_and(|edit| {
        proposal::parse_diff(edit).is_ok_and(|patches| {
            !patches.is_empty()
                && patches.iter().all(|patch| {
                    patch.path == p.destination.path
                        && is_safe_relative(&patch.path)
                        && !protected_path(&patch.path)
                })
        })
    });
    let editable = targets_ok
        && !p.sources.is_empty()
        && p.sources
            .iter()
            .all(|s| is_safe_relative(&s.path) && !protected_path(&s.path))
        && !protected_path(&p.destination.path)
        && p.destination.kind != "policy"
        && !names_policy
        && !names_decision;
    if !editable {
        p.edit = None;
        p.sources = Vec::<SourceHash>::new();
    }
    p.applicable = editable;
    p.layer = Layer::Semantic;
    p.evidence
        .retain(|entry| CODES.contains(&entry.as_str()) || known.contains_key(entry));
    p.reason = one_line(&p.reason, MAX_REASON);
    now.clone_into(&mut p.created_at);
    p.id = proposal_id(
        &Origin {
            path: p.origin.path.clone(),
            source: p.origin.source.clone(),
        },
        &Destination {
            path: p.destination.path.clone(),
            source: p.destination.source.clone(),
            kind: p.destination.kind.clone(),
            exists: p.destination.exists,
        },
        p.edit.as_deref(),
    );
    Some(p)
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/context/semantic.rs"]
mod tests;
