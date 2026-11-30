//! Deterministic plan fingerprint calculation.
//!
//! Canonicalizes task checkbox state (e.g. `[ ]`, `[x]`, `[X]`) across markdown
//! task list items and table cells, and strips the trailing wave-complete
//! marker (` ✅`) that the plan skill appends to a wave heading, so recording
//! progress during wave execution does not alter the plan fingerprint. Any
//! other modifications (instructions, task descriptions, headings, structure)
//! alter the fingerprint and trigger divergence detection.

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::plan_lint::PacketSource;
use crate::error::Failure;
use crate::infra::{fs, hash};

/// Canonicalize checkbox states in markdown text to unchecked `[ ]`.
///
/// Handles:
/// - Indented and unindented list task items starting with `- [ ]`, `- [x]`, `- [X]`
/// - Indented and unindented list task items starting with `* [ ]`, `* [x]`, `* [X]`
/// - Table cells containing `| [ ] |`, `| [x] |`, `| [X] |`
/// - Heading lines (`#...`) carrying a trailing ` ✅` wave-complete marker
///
/// Preserves exact content, indentation, and newlines outside checkbox markers.
pub(crate) fn normalize_checkboxes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let ends_with_newline = text.ends_with('\n');
    let mut lines = text.lines().peekable();

    while let Some(line) = lines.next() {
        normalize_line(line, &mut out);

        if lines.peek().is_some() || ends_with_newline {
            out.push('\n');
        }
    }

    if text.is_empty() {
        return String::new();
    }

    out
}

fn normalize_line(line: &str, out: &mut String) {
    let trimmed = line.trim_start();
    let indent_len = line.len() - trimmed.len();
    let indent = &line[..indent_len];

    if trimmed.starts_with('#') {
        out.push_str(indent);
        out.push_str(trimmed.strip_suffix(" ✅").unwrap_or(trimmed));
    } else if let Some(rest) = trimmed
        .strip_prefix("- [x] ")
        .or_else(|| trimmed.strip_prefix("- [X] "))
        .or_else(|| trimmed.strip_prefix("- [ ] "))
    {
        out.push_str(indent);
        out.push_str("- [ ] ");
        out.push_str(rest);
    } else if let Some(rest) = trimmed
        .strip_prefix("* [x] ")
        .or_else(|| trimmed.strip_prefix("* [X] "))
        .or_else(|| trimmed.strip_prefix("* [ ] "))
    {
        out.push_str(indent);
        out.push_str("* [ ] ");
        out.push_str(rest);
    } else if line.contains("| [x] |") || line.contains("| [X] |") {
        out.push_str(
            &line
                .replace("| [x] |", "| [ ] |")
                .replace("| [X] |", "| [ ] |"),
        );
    } else {
        out.push_str(line);
    }
}

/// Keep fenced examples and their line endings byte-for-byte. Fences close
/// with the opening marker and at least its length, so a shorter fence shown
/// as an example inside a longer one cannot expose the example to normalization.
fn normalize_bundle_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut open_fence = None;
    for line in text.split_inclusive('\n') {
        let content = line
            .strip_suffix("\r\n")
            .or_else(|| line.strip_suffix('\n'))
            .unwrap_or(line);
        let trimmed = content.trim_start();
        let fence = trimmed
            .bytes()
            .next()
            .filter(|byte| matches!(byte, b'`' | b'~'))
            .and_then(|marker| {
                let width = trimmed.bytes().take_while(|byte| *byte == marker).count();
                (width >= 3).then(|| (marker, width, trimmed.get(width..).unwrap_or_default()))
            });
        match (open_fence, fence) {
            (Some((opening, min)), Some((marker, width, rest)))
                if marker == opening && width >= min && rest.trim().is_empty() =>
            {
                open_fence = None;
                out.push_str(line);
            }
            (Some(_), _) => out.push_str(line),
            (None, Some((marker, width, rest))) if marker == b'~' || !rest.contains('`') => {
                open_fence = Some((marker, width));
                out.push_str(line);
            }
            (None, _) => {
                if trimmed.starts_with("### Wave ")
                    || trimmed.starts_with("- [")
                    || trimmed.starts_with("* [")
                    || (trimmed.starts_with('|') && trimmed.trim_end().ends_with('|'))
                {
                    normalize_line(content, &mut out);
                    out.push_str(line.get(content.len()..).unwrap_or_default());
                } else {
                    out.push_str(line);
                }
            }
        }
    }
    out
}

pub(crate) struct PlanIdentity {
    pub(crate) fingerprint: String,
    legacy_raw: Option<String>,
}

impl PlanIdentity {
    pub(crate) fn read(path: &Utf8Path) -> Result<Option<Self>, Failure> {
        let Some(content) = fs::read_text(path)? else {
            return Ok(None);
        };
        let packets = read_packets(&path.with_file_name("tasks"))?;
        Ok(Some(Self::from_sources(&content, &packets)))
    }

    pub(crate) fn require(path: &Utf8Path) -> Result<Self, Failure> {
        Self::read(path)?.ok_or_else(|| {
            Failure::blocked(
                "execute.plan_missing",
                format!("plan file `{path}` does not exist"),
            )
        })
    }

    /// Use already captured packet text when comparing the plan before and
    /// after a close stamp. A packet edited during the close stays unapproved.
    pub(crate) fn from_sources(content: &str, packets: &[PacketSource]) -> Self {
        if packets.is_empty() {
            return Self {
                fingerprint: hash::text(&normalize_checkboxes(content)),
                legacy_raw: Some(hash::text(content)),
            };
        }

        let mut framed = Vec::new();
        append_field(&mut framed, &normalize_bundle_markdown(content));
        for packet in packets {
            append_field(&mut framed, &packet.file);
            append_field(&mut framed, &normalize_bundle_markdown(&packet.text));
        }
        Self {
            fingerprint: format!("plan-bundle-v1:{}", hash::bytes(&framed)),
            legacy_raw: None,
        }
    }

    pub(crate) fn matches(&self, fingerprint: &str) -> bool {
        self.fingerprint == fingerprint || self.legacy_raw.as_deref() == Some(fingerprint)
    }
}

fn append_field(framed: &mut Vec<u8>, field: &str) {
    framed.extend_from_slice(field.len().to_string().as_bytes());
    framed.push(b':');
    framed.extend_from_slice(field.as_bytes());
}

/// `tasks/*.md` in name order.
pub(crate) fn read_packets(tasks: &Utf8Path) -> Result<Vec<PacketSource>, Failure> {
    if !fs::is_dir(tasks)? {
        return Ok(Vec::new());
    }
    let mut paths: Vec<Utf8PathBuf> = fs::read_dir(tasks)?
        .into_iter()
        .filter(|path| path.extension() == Some("md"))
        .collect();
    paths.sort();
    let mut packets = Vec::new();
    for path in paths {
        let (Some(file), Some(text)) = (path.file_name(), fs::read_text(&path)?) else {
            continue;
        };
        packets.push(PacketSource {
            file: file.to_owned(),
            text,
        });
    }
    Ok(packets)
}

/// Fingerprint the selected plan and its sorted Markdown packets together.
pub(crate) fn plan_bundle_fingerprint(path: &Utf8Path) -> Result<String, Failure> {
    Ok(PlanIdentity::require(path)?.fingerprint)
}

/// Legacy checkbox-normalized plan-only fingerprint for receipt fixtures.
#[cfg(test)]
pub(crate) fn normalized_plan_fingerprint(path: &Utf8Path) -> Result<String, Failure> {
    let content = fs::read_text(path)?.ok_or_else(|| {
        Failure::blocked(
            "execute.plan_missing",
            format!("plan file `{path}` does not exist"),
        )
    })?;
    Ok(hash::text(&normalize_checkboxes(&content)))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/plan/identity.rs"]
mod tests;
