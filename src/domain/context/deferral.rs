//! Deferring instruction sources on demand: the stub that takes the place of
//! content the user decided to keep out of the initial context.
//!
//! Pure. A deferral is the user's recorded decision
//! ([`Deferral`](super::profile::Deferral)); nothing here decides anything.
//! `policy` is out of reach twice over: only a region classified as
//! `instruction` is ever replaced, and a deferral whose content hash no longer
//! matches is ignored, so changed text is loaded rather than hidden.

use super::policy::LineRange;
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
    let regions = classify_hall(text);
    let mut stubs = Vec::new();
    let mut skipped = Vec::new();
    for d in deferrals {
        let found = regions.iter().find(|r| {
            SourceId::new(
                r.class,
                &format!("{path}#L{}-{}", r.lines.start, r.lines.end),
            )
            .as_str()
                == d.source
        });
        let Some(region) = found else {
            skipped.push((d.source.clone(), "not in the file"));
            continue;
        };
        if region.class.is_protected() || region.class != SourceClass::Instruction {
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

    let mut out = String::with_capacity(text.len());
    for (n, line) in text.split_inclusive('\n').enumerate() {
        let n = n + 1;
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
            None => out.push_str(line),
        }
    }
    Applied {
        text: out,
        stubs,
        skipped,
    }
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

/// The id of the instruction region of `text` that `source` names, with the
/// lines a stub for it stands for, when the file still holds it.
#[must_use]
pub fn locate(path: &str, text: &str, source: &str) -> Option<Located> {
    let regions = classify_hall(text);
    let region = regions.iter().find(|r| {
        r.class == SourceClass::Instruction
            && SourceId::new(
                r.class,
                &format!("{path}#L{}-{}", r.lines.start, r.lines.end),
            )
            .as_str()
                == source
    })?;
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
