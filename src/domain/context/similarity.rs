//! Files that say almost the same thing. Pure: it compares hashes of lines, so
//! no content is kept or shown.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use super::diagnosis::{file_of, loads};
use super::source::{ContextSource, Owner, Scope, SourceClass, SourceId};
use crate::domain::provider::Provider;

/// The share of their distinct lines two sources must have in common.
pub const NEAR_PERCENT: usize = 80;
/// Sources with fewer distinct lines are never compared.
pub const NEAR_MIN_LINES: usize = 10;

/// The hashes of a source's distinct lines, trimmed, blank ones left out.
pub type Lines = BTreeSet<u64>;

#[must_use]
pub fn lines_of(text: &str) -> Lines {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| {
            let mut hasher = DefaultHasher::new();
            line.hash(&mut hasher);
            hasher.finish()
        })
        .collect()
}

/// Sources that are near-duplicates of one another, through one or more pairs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NearDuplicate {
    /// Sorted.
    pub ids: Vec<SourceId>,
    /// Each shares at least this much with another of them: the lowest share
    /// among the pairs that link them. Two of them may share less.
    pub percent: usize,
}

/// The percent of distinct lines `a` and `b` share, when it reaches
/// [`NEAR_PERCENT`].
fn near(a: &Lines, b: &Lines) -> Option<usize> {
    let (small, large) = if a.len() <= b.len() { (a, b) } else { (b, a) };
    // The share cannot exceed small / large.
    if small.len() * 100 < large.len() * NEAR_PERCENT {
        return None;
    }
    let shared = small.intersection(large).count();
    let all = small.len() + large.len() - shared;
    (shared * 100 >= all * NEAR_PERCENT).then(|| shared * 100 / all)
}

/// Groups of authored instruction files and skills that one of `providers`
/// loads together and that are almost, but not exactly, the same.
///
/// Policy, plugin files, what ivar generates and import-only files are left
/// out, and a file is never compared with itself. Identical sources are
/// `context.duplicate`'s: of those a provider loads, one is compared, a
/// canonical source before a copy or another scope's listing of it.
#[must_use]
pub fn near_duplicates(
    sources: &[&ContextSource],
    lines: &BTreeMap<SourceId, Lines>,
    providers: &[Provider],
) -> Vec<NearDuplicate> {
    let by_id: BTreeMap<&SourceId, &ContextSource> = sources.iter().map(|s| (&s.id, *s)).collect();
    let mut comparable: Vec<(&ContextSource, &Lines)> = sources
        .iter()
        .filter(|s| {
            matches!(
                s.class,
                SourceClass::Instruction | SourceClass::Skill | SourceClass::External
            ) && matches!(s.owner, Owner::Project | Owner::User)
                && !s.import_only
        })
        .filter_map(|s| Some((*s, lines.get(&s.id)?)))
        .filter(|(_, lines)| lines.len() >= NEAR_MIN_LINES)
        .collect();
    // Canonical sources first, so that one stands for its identical copies.
    comparable.sort_by_key(|(s, _)| s.derived_from.is_some() || s.same_file_as.is_some());
    let mut groups: Vec<(BTreeSet<SourceId>, usize)> = Vec::new();
    for provider in providers {
        let mut versions = BTreeSet::new();
        let loaded: Vec<_> = comparable
            .iter()
            .filter(|(s, _)| loads(s, *provider) && versions.insert(&s.version))
            .collect();
        for (index, (a, a_lines)) in loaded.iter().enumerate() {
            for (b, b_lines) in loaded.iter().skip(index + 1) {
                if path_of(a, &by_id) != path_of(b, &by_id)
                    && let Some(percent) = near(a_lines, b_lines)
                {
                    join(&mut groups, &a.id, &b.id, percent);
                }
            }
        }
    }
    let mut found: Vec<NearDuplicate> = groups
        .into_iter()
        .map(|(ids, percent)| {
            // Providers may have compared different copies of one version, and
            // a third file may match both a region and the whole of one file.
            let mut kept: Vec<&ContextSource> = Vec::new();
            for (source, _) in comparable.iter().filter(|(s, _)| ids.contains(&s.id)) {
                if kept.iter().all(|k| {
                    k.version != source.version && path_of(k, &by_id) != path_of(source, &by_id)
                }) {
                    kept.push(source);
                }
            }
            let mut ids: Vec<SourceId> = kept.into_iter().map(|s| s.id.clone()).collect();
            ids.sort();
            NearDuplicate { ids, percent }
        })
        .collect();
    found.sort_by(|a, b| a.ids.cmp(&b.ids));
    found
}

/// The file `source` is, or is a region of: the regions of `HALL.md` have an
/// id each, and a link to it names only one of them.
fn path_of<'a>(
    source: &'a ContextSource,
    by_id: &BTreeMap<&'a SourceId, &'a ContextSource>,
) -> (&'a Scope, &'a str) {
    let file = by_id
        .get(file_of(&source.id, by_id))
        .copied()
        .unwrap_or(source);
    (&file.scope, &file.origin)
}

/// Add a pair, merging the groups it links.
fn join(groups: &mut Vec<(BTreeSet<SourceId>, usize)>, a: &SourceId, b: &SourceId, percent: usize) {
    let (linked, mut rest): (Vec<_>, Vec<_>) = std::mem::take(groups)
        .into_iter()
        .partition(|(ids, _)| ids.contains(a) || ids.contains(b));
    let mut merged = (BTreeSet::from([a.clone(), b.clone()]), percent);
    for (ids, lowest) in linked {
        merged.0.extend(ids);
        merged.1 = merged.1.min(lowest);
    }
    rest.push(merged);
    *groups = rest;
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/context/similarity.rs"]
mod tests;
