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

use serde::{Deserialize, Serialize};

use super::proposal::{
    self, Destination, Layer, Origin, Proposal, SourceHash, is_safe_relative, proposal_id,
};
use super::source::content_hash;
use crate::domain::finding::{Confidence, Severity};

/// The version of the agent's response.
pub const SCHEMA_VERSION: u32 = 1;

/// The version of the cache file. An older one counts as empty.
pub const CACHE_SCHEMA_VERSION: u32 = 2;

/// The three codes a semantic run may raise.
pub const CODES: [&str; 3] = [
    "context.conflict",
    "context.scope_too_broad",
    "context.stale_semantic",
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

/// The response of the `ivar-context` skill, as the agent printed it.
#[derive(Debug, Deserialize)]
pub struct Response {
    pub schema_version: u32,
    #[serde(default)]
    pub findings: Vec<RawFinding>,
    #[serde(default)]
    pub proposals: Vec<Proposal>,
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
        match normalise(candidate, known, now) {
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
    let mut ids: Vec<String> = Vec::new();
    for id in raw.source_ids {
        if known.contains_key(&id) && !ids.contains(&id) {
            ids.push(id);
        }
    }
    let policy = |id: &String| known.get(id).is_some_and(|k| k.policy);
    match code {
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

// ---------------------------------------------------------------------------
// The cache

/// What one cached finding keeps: code, source ids, severity and confidence.
/// No evidence text and no excerpts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cached {
    pub code: String,
    pub source_ids: Vec<String>,
    pub severity: String,
    pub confidence: Confidence,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pieces: Pieces,
}

impl Cached {
    /// The finding, when it is well formed and every id is a source of
    /// `known`: a hand-edited cache never reaches the output.
    fn restore(&self, known: &BTreeMap<String, Known>) -> Option<Accepted> {
        let code = CODES.into_iter().find(|code| *code == self.code)?;
        if self.severity != Severity::Warning.as_str()
            || self.source_ids.is_empty()
            || !self.source_ids.iter().all(|id| known.contains_key(id))
        {
            return None;
        }
        Some(Accepted {
            code,
            source_ids: self.source_ids.clone(),
            confidence: self.confidence,
            action: String::new(),
            pieces: self.pieces.clone(),
        })
    }
}

/// Whether `id` was analysed with the text it has now.
#[must_use]
pub fn analysed(covered: &BTreeMap<String, String>, id: &str, source: &Known) -> bool {
    covered.get(id) == Some(&source.hash)
}

/// `(covered, total)` over the candidates of `all`. A policy region is input,
/// not something to cover.
#[must_use]
pub fn coverage(
    covered: &BTreeMap<String, String>,
    all: &BTreeMap<String, Known>,
) -> (usize, usize) {
    let candidates = || all.iter().filter(|(_, source)| !source.policy);
    let done = candidates()
        .filter(|(id, source)| analysed(covered, id, source))
        .count();
    (done, candidates().count())
}

/// Whether what an earlier run said about `ids`, on those `pieces`, stands
/// after a run that sends `batch`: every source is unchanged since it was read
/// and at least one piece is not looked at again.
#[must_use]
pub fn outlives(
    ids: &[&String],
    pieces: Option<&Pieces>,
    covered: &BTreeMap<String, String>,
    all: &BTreeMap<String, Known>,
    batch: &Batch,
) -> bool {
    let again = |id: &String| {
        let at = pieces.and_then(|p| p.get(id)).copied().unwrap_or_default();
        batch
            .get(id)
            .is_some_and(|sent| sent.start == at || sent.contains(&at))
    };
    ids.iter().all(|id| {
        all.get(*id)
            .is_some_and(|source| analysed(covered, id, source))
    }) && !ids.iter().all(|id| again(id))
}

/// How far a source read in pieces has been read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Progress {
    /// The hash of the text being read: another one starts over.
    pub hash: String,
    /// The byte the next run reads from.
    pub offset: usize,
}

/// Whose turn it is to be sent again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turns {
    /// Candidate id to the number of the run that last sent it.
    #[serde(default)]
    pub last_sent: BTreeMap<String, u64>,
    /// Source id, then the byte its piece starts at, to the last id that piece
    /// took in turn beside it.
    #[serde(default)]
    pub beside: BTreeMap<String, BTreeMap<usize, String>>,
}

/// `.ivar/context/semantic-cache.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cache {
    pub schema_version: u32,
    pub key: String,
    pub findings: Vec<Cached>,
    /// Source id to the hash of the text it had when it was last analysed.
    #[serde(default)]
    pub covered: BTreeMap<String, String>,
    /// The version of the `ivar-context` skill that read `covered` and raised
    /// `findings`. Empty in a cache that does not say.
    #[serde(default)]
    pub skill_version: String,
    /// The sources read in pieces that the next run does not start over:
    /// those `covered` does not hold yet, and those being read again.
    #[serde(default)]
    pub partial: BTreeMap<String, Progress>,
    /// Proposal id to the [`Pieces`] it was raised on.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub proposal_pieces: BTreeMap<String, Pieces>,
    #[serde(default)]
    pub turns: Turns,
}

impl Cache {
    /// The cache of `accepted` under `key`.
    #[must_use]
    pub fn of(key: &str, accepted: &[Accepted]) -> Self {
        Self {
            schema_version: CACHE_SCHEMA_VERSION,
            key: key.to_owned(),
            findings: accepted
                .iter()
                .map(|a| Cached {
                    code: a.code.to_owned(),
                    source_ids: a.source_ids.clone(),
                    severity: Severity::Warning.as_str().to_owned(),
                    confidence: a.confidence,
                    pieces: a.pieces.clone(),
                })
                .collect(),
            covered: BTreeMap::new(),
            skill_version: String::new(),
            partial: BTreeMap::new(),
            proposal_pieces: BTreeMap::new(),
            turns: Turns::default(),
        }
    }

    /// This cache, when this version of ivar wrote it.
    #[must_use]
    pub fn current(self) -> Option<Self> {
        (self.schema_version == CACHE_SCHEMA_VERSION).then_some(self)
    }

    /// The findings of a cache that is current for `key` and well formed. A
    /// code ivar does not know, or ids that are not sources of this hall, make
    /// it a miss.
    #[must_use]
    pub fn reuse(&self, key: &str, known: &BTreeMap<String, Known>) -> Option<Vec<Accepted>> {
        if self.schema_version != CACHE_SCHEMA_VERSION || self.key != key {
            return None;
        }
        self.findings.iter().map(|c| c.restore(known)).collect()
    }

    /// Source id to the hash of the text read, whole or so far.
    #[must_use]
    pub fn read_so_far(&self) -> BTreeMap<String, String> {
        let partial = self.partial.iter().map(|(id, p)| (id, &p.hash));
        self.covered
            .iter()
            .chain(partial)
            .map(|(id, hash)| (id.clone(), hash.clone()))
            .collect()
    }

    /// The earlier findings a run over `batch` does not replace.
    #[must_use]
    pub fn carried(&self, all: &BTreeMap<String, Known>, batch: &Batch) -> Vec<Accepted> {
        let read = self.read_so_far();
        self.findings
            .iter()
            .filter(|c| {
                let ids: Vec<&String> = c.source_ids.iter().collect();
                outlives(&ids, Some(&c.pieces), &read, all, batch)
            })
            .filter_map(|c| c.restore(all))
            .collect()
    }
}

/// The cache key: sha256 over the sorted source ids of the hall with their full
/// content hashes, the skill version and the cache version.
#[must_use]
pub fn cache_key(known: &BTreeMap<String, Known>, skill_version: &str) -> String {
    let mut text = String::new();
    for (id, source) in known {
        text.push_str(id);
        text.push('\t');
        text.push_str(&source.hash);
        text.push('\n');
    }
    text.push_str("skill\t");
    text.push_str(skill_version);
    text.push_str("\nschema\t");
    text.push_str(&CACHE_SCHEMA_VERSION.to_string());
    text.push('\n');
    content_hash(text.as_bytes())
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/context/semantic.rs"]
mod tests;
