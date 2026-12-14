//! A saved inventory and the difference between two. Pure: records hold ids,
//! hashes and counts, never content.

use std::collections::BTreeMap;

use super::measurement::{Part, TokenRange};
use super::source::SourceClass;

/// One measured part of a source, as a snapshot keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub id: String,
    pub part: String,
    pub class: String,
    pub scope: String,
    /// sha256 of the measured text.
    pub hash: String,
    pub bytes: u64,
    pub tokens: TokenRange,
    /// The method, encoder, family and factors version of `tokens`. Counts
    /// compare only when these are equal.
    pub basis: String,
    /// False for a copy whose canonical source is also listed.
    pub counted: bool,
}

impl Record {
    /// The part to compare a saved record as: repo instruction files were
    /// recorded `whole` before they were measured as `body`.
    #[must_use]
    pub fn current_part(&self) -> &str {
        let renamed = self.part == Part::Whole.as_str()
            && self.class == SourceClass::Instruction.as_str()
            && self.scope.starts_with("repo:");
        if renamed {
            Part::Body.as_str()
        } else {
            &self.part
        }
    }
}

/// A source present on both sides that differs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub before: Record,
    pub after: Record,
    /// The old tokens on the new basis; `None` when they are incomparable.
    pub before_tokens: Option<TokenRange>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diff {
    pub added: Vec<Record>,
    pub removed: Vec<Record>,
    pub changed: Vec<Change>,
}

/// What names the same source in two inventories: its id without the line
/// range, numbered in file order, so an edit that moves the lines of a region
/// reads as a change rather than a removal and an addition.
fn keyed(records: &[Record]) -> BTreeMap<(String, usize, String), Record> {
    let mut ordered: Vec<(&str, usize, &Record)> = records
        .iter()
        .map(|r| match r.id.split_once("#L") {
            Some((file, lines)) => {
                let start = lines.split('-').next().and_then(|n| n.parse().ok());
                (file, start.unwrap_or_default(), r)
            }
            None => (r.id.as_str(), 0, r),
        })
        .collect();
    ordered.sort_by(|a, b| (a.0, a.2.current_part(), a.1).cmp(&(b.0, b.2.current_part(), b.1)));
    let mut seen: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    ordered
        .into_iter()
        .map(|(file, _, r)| {
            let part = r.current_part();
            let nth = seen.entry((file, part)).or_default();
            *nth += 1;
            ((file.to_owned(), *nth, part.to_owned()), r.clone())
        })
        .collect()
}

/// Whether anything but the id differs.
fn differs(a: &Record, b: &Record) -> bool {
    (&a.hash, a.bytes, a.tokens, &a.basis, &a.scope)
        != (&b.hash, b.bytes, b.tokens, &b.basis, &b.scope)
}

/// Compare two inventories. `recount` answers the tokens of a content hash on
/// a basis, when they are known.
#[must_use]
pub fn diff(
    before: &[Record],
    after: &[Record],
    recount: impl Fn(&str, &str) -> Option<TokenRange>,
) -> Diff {
    let mut old = keyed(before);
    let mut out = Diff::default();
    for (key, new) in keyed(after) {
        let Some(was) = old.remove(&key) else {
            out.added.push(new);
            continue;
        };
        if !differs(&was, &new) {
            continue;
        }
        let before_tokens = if was.basis == new.basis {
            Some(was.tokens)
        } else {
            recount(&was.hash, &new.basis)
        };
        out.changed.push(Change {
            before: was,
            after: new,
            before_tokens,
        });
    }
    out.removed = old.into_values().collect();
    out
}
