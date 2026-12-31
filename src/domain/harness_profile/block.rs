//! The one delimited block the profile owns in a provider's instruction file.

use std::ops::Range;

use super::Instructions;
use super::validation::analyze;

pub(crate) const START: &str = "<!-- ivar:profile:start -->";
pub(crate) const END: &str = "<!-- ivar:profile:end -->";

/// Whether the text holds, or is part of, an installed block.
pub(crate) fn holds_marker(text: &[u8]) -> bool {
    [START, END].iter().any(|marker| {
        text.windows(marker.len())
            .any(|part| part == marker.as_bytes())
    })
}

/// Build the block from the portable fragments, common first. `kind` names the
/// provider whose Markdown rules apply.
pub(crate) fn compose(kind: Instructions, fragments: &[&str]) -> Result<String, &'static str> {
    let mut bodies = Vec::new();
    for fragment in fragments {
        if fragment.contains(START) || fragment.contains(END) {
            return Err("versioned instructions contain a profile marker");
        }
        if analyze(kind, fragment).open_fence {
            return Err("an instruction fragment leaves a code fence open");
        }
        let body = fragment.trim_end_matches(['\n', '\r']);
        if !body.is_empty() {
            bodies.push(body);
        }
    }
    let block = format!("{START}\n{}\n{END}", bodies.join("\n\n"));
    if !analyze(kind, &block).imports.is_empty() {
        return Err("the composed instructions would activate an import");
    }
    if find(kind, &block)? != Some(0..block.len()) {
        return Err("the composed instructions change the block boundaries");
    }
    Ok(block)
}

/// Locate the block, from the start of its first marker to the end of its last.
pub(crate) fn find(kind: Instructions, text: &str) -> Result<Option<Range<usize>>, &'static str> {
    let starts: Vec<_> = text.match_indices(START).map(|(at, _)| at).collect();
    let ends: Vec<_> = text.match_indices(END).map(|(at, _)| at).collect();
    if starts.is_empty() && ends.is_empty() {
        return Ok(None);
    }
    let ([start], [end]) = (starts.as_slice(), ends.as_slice()) else {
        return Err("duplicate or incomplete profile markers");
    };
    if start >= end {
        return Err("profile markers are out of order");
    }
    let fences = analyze(kind, text).fences;
    for (at, marker) in [(*start, START), (*end, END)] {
        let before = text.get(..at).unwrap_or_default();
        let after = text.get(at + marker.len()..).unwrap_or_default();
        if !(before.is_empty() || before.ends_with('\n'))
            || !(after.is_empty() || after.starts_with('\n') || after.starts_with("\r\n"))
            || fences.iter().any(|fence| fence.contains(&at))
        {
            return Err("a profile marker is not on its own line outside code");
        }
    }
    Ok(Some(*start..end + END.len()))
}

/// Whether the whole text is what the block holds, trailing line breaks aside,
/// so that keeping it next to the block would load it twice.
pub(crate) fn repeats(text: &str, block: &str) -> bool {
    let body = block
        .strip_prefix(START)
        .and_then(|rest| rest.strip_suffix(END))
        .and_then(|rest| rest.strip_prefix('\n'))
        .and_then(|rest| rest.strip_suffix('\n'));
    body.is_some_and(|body| !body.is_empty() && text.trim_end_matches(['\n', '\r']) == body)
}

/// What the first installation of the block did to the text around it.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Added<'a> {
    /// It put this ahead of the block.
    Separator(&'a str),
    /// It put the block in place of this text.
    Replacement(&'a str),
}

/// Install, replace or remove the block, keeping every other byte and the
/// meaning of every import outside it. A removal undoes `added`, when that is
/// known.
pub(crate) fn place(
    kind: Instructions,
    document: &str,
    block: Option<&str>,
    added: Option<Added<'_>>,
) -> Result<String, &'static str> {
    let current = find(kind, document)?;
    let (replaced, inserted) = match (current, block) {
        (None, None) => return Ok(document.to_owned()),
        (None, Some(block)) => {
            let gap = if document.is_empty() || document.ends_with("\n\n") {
                ""
            } else if document.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            (document.len()..document.len(), format!("{gap}{block}\n"))
        }
        (Some(region), Some(block)) => (region, block.to_owned()),
        (Some(region), None) => {
            let mut start = region.start;
            if let Some(Added::Separator(separator)) = added
                && document
                    .get(..start)
                    .is_some_and(|before| before.ends_with(separator))
            {
                start -= separator.len();
            }
            let after = document.get(region.end..).unwrap_or_default();
            let newline = ["\r\n", "\n"]
                .into_iter()
                .find(|newline| after.starts_with(newline))
                .map_or(0, str::len);
            let mut restored = String::new();
            if let Some(Added::Replacement(text)) = added {
                restored.push_str(text);
                // Text without a final line break must not join what follows.
                if !text.ends_with('\n') && after.len() > newline {
                    restored.push_str(after.get(..newline).unwrap_or_default());
                }
            }
            (start..region.end + newline, restored)
        }
    };
    let prefix = document.get(..replaced.start).unwrap_or_default();
    let suffix = document.get(replaced.end..).unwrap_or_default();
    let result = format!("{prefix}{inserted}{suffix}");

    let found = find(kind, &result)?;
    if found.is_some() != block.is_some() {
        return Err("the change would alter the block boundaries");
    }
    let inserted_end = replaced.start + inserted.len();
    // An import is identified by where it sits among the preserved bytes.
    let preserved = |text: &str, end: usize| {
        analyze(kind, text)
            .imports
            .into_iter()
            .filter_map(|import| {
                if import.start < replaced.start {
                    Some((false, import.start))
                } else {
                    (import.start >= end).then(|| (true, import.start - end))
                }
            })
            .collect::<Vec<_>>()
    };
    let activates = analyze(kind, &result)
        .imports
        .iter()
        .any(|import| (replaced.start..inserted_end).contains(&import.start));
    if activates || preserved(document, replaced.end) != preserved(&result, inserted_end) {
        return Err("the change would alter which imports are active");
    }
    Ok(result)
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/harness_profile/block.rs"]
mod tests;
