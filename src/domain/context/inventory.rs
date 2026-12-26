//! An inventory: every measured part of every source, and the totals a view
//! shows. Pure: the numbers arrive already measured.

use std::collections::HashSet;

use super::measurement::{Part, TokenRange};
use super::source::{ContextSource, SourceClass, SourceId, counted};

/// One measured part of a source. A skill is two entries: its catalog entry
/// and its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub source: ContextSource,
    pub part: Part,
    pub bytes: u64,
    pub tokens: TokenRange,
}

/// What one class weighs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClassTotal {
    pub class: SourceClass,
    pub sources: usize,
    /// Loaded when the session starts.
    pub bytes: u64,
    pub tokens: TokenRange,
    /// Loaded only on use: skill bodies.
    pub on_demand_bytes: u64,
    pub on_demand_tokens: TokenRange,
}

/// The entries that count: those of a source whose canonical copy is not also
/// present, and each source once.
#[must_use]
pub fn counted_entries(entries: &[Entry]) -> Vec<&Entry> {
    let mut seen = HashSet::new();
    let mut sources: Vec<ContextSource> = Vec::new();
    for entry in entries {
        if seen.insert(entry.source.id.clone()) {
            sources.push(entry.source.clone());
        }
    }
    let kept: HashSet<SourceId> = counted(&sources)
        .into_iter()
        .map(|s| s.id.clone())
        .collect();
    entries
        .iter()
        .filter(|e| kept.contains(&e.source.id))
        .collect()
}

/// The entries each scope loads: a file several scopes reach is there once for
/// each, and copies are left out. For checks of what one scope or file holds;
/// totals use [`counted_entries`].
#[must_use]
pub fn scoped_entries(entries: &[Entry]) -> Vec<&Entry> {
    entries.iter().filter(|e| !e.source.is_copy()).collect()
}

/// Totals per class, heaviest first (by the top of the up-front token range,
/// then by class order). A class with nothing counted is left out.
#[must_use]
pub fn by_class(entries: &[Entry]) -> Vec<ClassTotal> {
    let counted = counted_entries(entries);
    let mut totals: Vec<ClassTotal> = SourceClass::ALL
        .iter()
        .filter_map(|class| {
            let of_class: Vec<&&Entry> = counted
                .iter()
                .filter(|e| e.source.class == *class)
                .collect();
            if of_class.is_empty() {
                return None;
            }
            let ids: HashSet<&SourceId> = of_class.iter().map(|e| &e.source.id).collect();
            let sum = |on_demand: bool| {
                of_class
                    .iter()
                    .filter(|e| (e.part == Part::Body) == on_demand)
                    .fold((0, TokenRange::ZERO), |(bytes, tokens), e| {
                        (bytes + e.bytes, tokens.plus(e.tokens))
                    })
            };
            let (bytes, tokens) = sum(false);
            let (on_demand_bytes, on_demand_tokens) = sum(true);
            Some(ClassTotal {
                class: *class,
                sources: ids.len(),
                bytes,
                tokens,
                on_demand_bytes,
                on_demand_tokens,
            })
        })
        .collect();
    totals.sort_by(|a, b| {
        b.tokens
            .max
            .cmp(&a.tokens.max)
            .then_with(|| a.class.cmp(&b.class))
    });
    totals
}
