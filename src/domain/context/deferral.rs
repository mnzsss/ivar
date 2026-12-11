//! Deferring instruction sources on demand: the stub that takes the place of
//! content the user decided to keep out of the initial context.
//!
//! Pure. A deferral is the user's recorded decision
//! ([`Deferral`](super::profile::Deferral)); nothing here decides anything.
//! `policy` is out of reach twice over: only a region classified as
//! `instruction` is ever replaced, and a deferral whose content hash no longer
//! matches is ignored, so changed text is loaded rather than hidden.

use super::policy::{self, LineRange};
use super::profile::Deferral;
use super::source::{HallRegion, SourceClass, SourceId, classify_hall};

/// What a stub says about the source it stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stub {
    /// The source id, which `context_inspect` opens.
    pub id: String,
    /// Logical path, relative to the hall.
    pub path: String,
    pub lines: LineRange,
    pub bytes: usize,
    pub reason: String,
}

impl Stub {
    /// The text that takes the source's place: one line, no comment marker, so
    /// a reason cannot open or close a policy block.
    #[must_use]
    pub fn render(&self) -> String {
        let reason = self
            .reason
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .replace("<!--", "")
            .replace("-->", "");
        format!(
            "> **Deferred instruction** `{id}`: path `{path}` ({lines}), {bytes} bytes. Reason: {reason}. \
             Open it on demand with the `context_inspect` tool, passing `source_id` `{id}`.",
            id = self.id,
            path = self.path,
            lines = self.lines,
            bytes = self.bytes,
        )
    }
}

/// `text` with the deferred regions replaced, and what was done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub text: String,
    pub stubs: Vec<Stub>,
    /// Deferrals not applied, with why: the source is not there, changed since
    /// the decision, or shares a line with another region.
    pub skipped: Vec<(String, &'static str)>,
}

/// Replace every instruction region of the hall's `HALL.md` named by a
/// deferral with a stub.
#[must_use]
pub fn apply(path: &str, text: &str, deferrals: &[&Deferral]) -> Applied {
    render(path, text, deferrals, None)
}

/// What a session's view dir carries of `HALL.md`: the text without its
/// `ivar:policy` blocks (the hall root delivers those, once), without the
/// instruction regions `admits` refuses, and with the regions a deferral names
/// replaced by stubs.
///
/// `admits` is asked with a region's source id and class. A region that shares
/// every line with another region is kept, never guessed at.
#[must_use]
pub fn view(path: &str, text: &str, deferrals: &[&Deferral], admits: Admits<'_>) -> Applied {
    render(path, text, deferrals, Some(admits))
}

/// Whether the profile loads a source: its id and class.
type Admits<'a> = &'a dyn Fn(&str, SourceClass) -> bool;

fn render(path: &str, text: &str, deferrals: &[&Deferral], admits: Option<Admits<'_>>) -> Applied {
    let regions = classify_hall(text);
    // Lines of instruction regions the profile does not admit.
    let dropped = admits.map_or_else(Vec::new, |admits| dropped_lines(path, &regions, admits));
    let is_dropped = |n: usize| dropped.iter().any(|r| r.start <= n && n <= r.end);
    let mut stubs = Vec::new();
    let mut skipped = Vec::new();
    for d in deferrals {
        let found = find_region(&regions, path, &d.source);
        let Some(region) = found else {
            skipped.push((d.source.clone(), "not in the file"));
            continue;
        };
        if region.class != SourceClass::Instruction {
            skipped.push((d.source.clone(), "not an instruction"));
            continue;
        }
        // A region that starts or ends mid-line (right after a marker) shares
        // that line with its neighbour; the stub takes only the lines it owns.
        let Some(owned) = owned_lines(&regions, region) else {
            skipped.push((d.source.clone(), "shares every line with another region"));
            continue;
        };
        let slice = lines(text, region.lines);
        if !d.covers(slice.as_bytes()) {
            skipped.push((d.source.clone(), "changed since the decision"));
            continue;
        }
        if is_dropped(owned.start) {
            // Not loaded at all: nothing to defer.
            continue;
        }
        stubs.push(Stub {
            id: d.source.clone(),
            path: path.to_owned(),
            lines: owned,
            bytes: lines(text, owned).len(),
            reason: d.reason.clone(),
        });
    }
    stubs.sort_by_key(|s| s.lines.start);
    stubs.dedup_by(|a, b| a.id == b.id);

    // Policy blocks leave the view by bytes, so a marker that shares its line
    // with other text takes only its own bytes with it.
    let policy_bytes: Vec<std::ops::Range<usize>> = if admits.is_some() {
        policy::scan(text)
            .policy
            .into_iter()
            .map(|b| b.bytes)
            .collect()
    } else {
        Vec::new()
    };

    let mut out = String::with_capacity(text.len());
    let mut offset = 0;
    for (n, line) in text.split_inclusive('\n').enumerate() {
        let n = n + 1;
        let line_start = offset;
        offset += line.len();
        match stubs
            .iter()
            .find(|s| s.lines.start <= n && n <= s.lines.end)
        {
            Some(stub) if stub.lines.start == n => {
                out.push_str(&stub.render());
                if lines(text, stub.lines).ends_with('\n') {
                    out.push('\n');
                }
            }
            Some(_) => {}
            None if is_dropped(n) => {}
            None => {
                if let Some(kept) = without_ranges(line, line_start, &policy_bytes) {
                    out.push_str(&kept);
                }
            }
        }
    }
    Applied {
        text: out,
        stubs,
        skipped,
    }
}

/// `line` (which starts at byte `start` of the file) minus the bytes in
/// `ranges`. `None` when that leaves nothing but whitespace from a line that
/// had bytes removed, so a policy block takes its marker lines with it.
fn without_ranges(line: &str, start: usize, ranges: &[std::ops::Range<usize>]) -> Option<String> {
    let end = start + line.len();
    if !ranges.iter().any(|r| r.start < end && start < r.end) {
        return Some(line.to_owned());
    }
    let mut kept = String::new();
    for (i, ch) in line.char_indices() {
        let at = start + i;
        if !ranges.iter().any(|r| r.start <= at && at < r.end) {
            kept.push(ch);
        }
    }
    (!kept.trim().is_empty()).then_some(kept)
}

/// The source id of `region` in `path`.
fn region_id(path: &str, region: &HallRegion) -> SourceId {
    SourceId::new(
        region.class,
        &format!("{path}#L{}-{}", region.lines.start, region.lines.end),
    )
}

/// The lines of the instruction regions `admits` refuses. A refused region
/// that shares every line with another is kept, never guessed at.
///
/// Each region costs a scan of all regions per line (`owned_lines`), so this is
/// quadratic in the size of `HALL.md`; fine for hand-written instruction files.
fn dropped_lines(path: &str, regions: &[HallRegion], admits: Admits<'_>) -> Vec<LineRange> {
    regions
        .iter()
        .filter(|region| {
            region.class == SourceClass::Instruction
                && !admits(region_id(path, region).as_str(), region.class)
        })
        .filter_map(|region| owned_lines(regions, region))
        .collect()
}

/// The lines of `region` no other region touches, or `None` when none is left.
fn owned_lines(regions: &[HallRegion], region: &HallRegion) -> Option<LineRange> {
    let shared = |n: usize| {
        regions
            .iter()
            .any(|o| !std::ptr::eq(o, region) && o.lines.start <= n && n <= o.lines.end)
    };
    let mut start = region.lines.start;
    let mut end = region.lines.end;
    while start <= end && shared(start) {
        start += 1;
    }
    while end >= start && shared(end) {
        end -= 1;
    }
    (start <= end).then_some(LineRange { start, end })
}

/// The region of `regions` whose source id in `path` is `source`.
fn find_region<'a>(regions: &'a [HallRegion], path: &str, source: &str) -> Option<&'a HallRegion> {
    regions
        .iter()
        .find(|r| region_id(path, r).as_str() == source)
}

/// The instruction region of `text` that `source` names, with the lines a
/// stub for it stands for, when the file still holds it.
#[must_use]
pub fn locate(path: &str, text: &str, source: &str) -> Option<Located> {
    let regions = classify_hall(text);
    let region =
        find_region(&regions, path, source).filter(|r| r.class == SourceClass::Instruction)?;
    let owned = owned_lines(&regions, region)?;
    Some(Located {
        lines: owned,
        content: lines(text, owned),
        inventoried: lines(text, region.lines),
    })
}

/// A deferrable region found in a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Located {
    /// The lines a stub stands for.
    pub lines: LineRange,
    /// Their text: what an agent opens.
    pub content: String,
    /// The text of the whole region as the inventory hashes it, which is what
    /// a decision is about.
    pub inventoried: String,
}

/// The lines of `range`, line breaks included.
#[must_use]
pub fn lines(text: &str, range: LineRange) -> String {
    text.split_inclusive('\n')
        .skip(range.start.saturating_sub(1))
        .take(range.end.saturating_sub(range.start) + 1)
        .collect()
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/context/deferral.rs"]
mod tests;
