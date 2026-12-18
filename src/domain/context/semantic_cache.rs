//! The cache of `ivar doctor --semantic`: which sources were read at which
//! text, the findings they raised, and whose turn it is to be sent again.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::semantic::{Accepted, Batch, CACHE_SCHEMA_VERSION, CODES, Known, Pieces};
use super::source::content_hash;
use crate::domain::finding::{Confidence, Severity};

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
    /// The version of the `ivar-audit-context-rules` skill that read `covered` and raised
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
