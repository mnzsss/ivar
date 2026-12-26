//! What each repo's sources weigh.

use std::collections::{BTreeMap, HashSet};

use super::inventory::Entry;
use super::measurement::{Part, TokenRange};
use super::source::{Scope, SourceClass, SourceId};

/// What one repo weighs. A file it shares with another scope is included, so
/// the repos can add up to more than the hall's total.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoTotal {
    pub repo: String,
    pub sources: usize,
    /// Loaded when the session starts: the catalog entries of its skills.
    pub bytes: u64,
    pub tokens: TokenRange,
    /// Loaded only on use: its instruction files and skill bodies.
    pub on_demand_bytes: u64,
    pub on_demand_tokens: TokenRange,
    /// The part of both that is a file another scope also lists.
    pub shared_bytes: u64,
}

/// Totals per repo, heaviest first, then by name. A skill copied into several
/// directories of one repo counts once. `only` limits the totals to one class,
/// not which files count as shared.
#[must_use]
pub fn by_repo(entries: &[Entry], only: Option<SourceClass>) -> Vec<RepoTotal> {
    let pointed_at: HashSet<&SourceId> = entries
        .iter()
        .filter_map(|e| e.source.same_file_as.as_ref())
        .collect();
    let mut repos: BTreeMap<&str, (HashSet<&SourceId>, RepoTotal)> = BTreeMap::new();
    for entry in entries {
        let source = &entry.source;
        if only.is_some_and(|class| class != source.class) {
            continue;
        }
        let Scope::Repo(name) = &source.scope else {
            continue;
        };
        // A copy inside the repo. A shared instruction file also has
        // `derived_from`, and stays.
        if source.class == SourceClass::Skill && source.derived_from.is_some() {
            continue;
        }
        let (ids, total) = repos.entry(name).or_insert_with(|| {
            let total = RepoTotal {
                repo: name.clone(),
                sources: 0,
                bytes: 0,
                tokens: TokenRange::ZERO,
                on_demand_bytes: 0,
                on_demand_tokens: TokenRange::ZERO,
                shared_bytes: 0,
            };
            (HashSet::new(), total)
        });
        ids.insert(&source.id);
        total.sources = ids.len();
        if entry.part == Part::Body {
            total.on_demand_bytes += entry.bytes;
            total.on_demand_tokens = total.on_demand_tokens.plus(entry.tokens);
        } else {
            total.bytes += entry.bytes;
            total.tokens = total.tokens.plus(entry.tokens);
        }
        if source.same_file_as.is_some() || pointed_at.contains(&source.id) {
            total.shared_bytes += entry.bytes;
        }
    }
    let mut totals: Vec<RepoTotal> = repos.into_values().map(|(_, total)| total).collect();
    let weight = |t: &RepoTotal| t.tokens.plus(t.on_demand_tokens).max;
    totals.sort_by(|a, b| weight(b).cmp(&weight(a)).then_with(|| a.repo.cmp(&b.repo)));
    totals
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/context/repo_total.rs"]
mod tests;
