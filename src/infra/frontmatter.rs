//! Markdown frontmatter: split, parse, emit.
//!
//! This is the **only** module in the crate that touches YAML. That is
//! deliberate: the YAML crate choice carries the most residual risk in the
//! dependency set (`serde_yaml` is abandoned; the replacement is young), so it is
//! quarantined behind a two-function surface. Swapping the parser must be a
//! one-file change. No `serde_saphyr` type appears in any signature here — only
//! `&str` in, `T: Serialize` / `T: DeserializeOwned` across the boundary.
//!
//! # Where frontmatter appears
//!
//! - skill definitions — read
//! - `plan.md`, `requirements.md`, `analysis.md` — read, and **written back**:
//!   closing a feature records `outcome` and `closed_at`. Round-trip is required,
//!   not optional.
//!
//! # Contract
//!
//! - `split(source)` — separate the frontmatter block from the body. A leading
//!   `---` fence, the block, a closing `---` fence, then the body. No frontmatter
//!   is a normal case, not an error: the whole input is body.
//! - `parse::<T>(source)` — split, then deserialize the block into `T`. No
//!   frontmatter and an empty frontmatter block both deserialize as an empty
//!   YAML mapping — that only succeeds if `T` tolerates one (e.g. every field has
//!   a default).
//! - `replace(source, &new_frontmatter)` — re-emit with the frontmatter replaced
//!   and **the body untouched, byte-for-byte**. A human wrote that body; do not
//!   reflow it, do not renormalise its line endings.
//! - `set_key(source, key, &value)` and `remove_key(source, key)` — change one
//!   top-level key of a header somebody else wrote. Every other key keeps its
//!   lines, so a field this crate does not know survives.
//! - `repaired(source)` — put quotes around a value that keeps a header somebody
//!   else wrote from being YAML.
//!
//! # Details worth getting right the first time
//!
//! Splitting is hand-rolled — finding a `---` fence does not need a crate. Watch:
//! a fence must be at the very start of the input; `---` inside the body is not a
//! terminator once the block has closed; `\r\n` inputs exist and the body must
//! survive them unchanged; an unterminated opening fence is a hard error naming
//! the line, not a silent "no frontmatter".
//!
//! A fence line must be *exactly* `---` (with an optional trailing `\r`) — a line
//! with trailing text or extra dashes does not count, and is treated as body.

use std::borrow::Cow;
use std::collections::BTreeMap;

use camino::Utf8Path;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::Failure;

/// The fence line every frontmatter block opens and closes with.
const FENCE: &str = "---";

/// Something that went wrong turning frontmatter text into data, or back.
#[derive(Debug, thiserror::Error)]
pub enum FrontmatterError {
    /// The document opens a `---` fence but the matching closing fence never
    /// appears before end of input.
    #[error(
        "unterminated frontmatter: opening `---` fence at line {line} has no matching closing `---`"
    )]
    UnterminatedFence {
        /// The line the opening fence is on. Always 1, since a fence must sit at
        /// the very start of the input — kept as a field rather than a constant
        /// so the message stays honest if that constraint ever relaxes.
        line: usize,
    },

    /// The frontmatter block is not valid YAML.
    #[error("frontmatter is not valid YAML: {0}")]
    Invalid(#[source] serde_saphyr::DeserializeError),

    /// A value could not be rendered as YAML frontmatter.
    #[error("frontmatter could not be rendered as YAML: {0}")]
    Unrenderable(#[source] serde_saphyr::SerializeError),
}

impl From<FrontmatterError> for Failure {
    fn from(error: FrontmatterError) -> Self {
        match error {
            FrontmatterError::UnterminatedFence { line } => {
                Failure::failed("frontmatter.unterminated_fence", error.to_string())
                    .expected("a closing `---` fence")
                    .actual(format!("no closing fence after line {line}"))
            }
            FrontmatterError::Invalid(_) => {
                Failure::failed("frontmatter.invalid_yaml", error.to_string())
            }
            FrontmatterError::Unrenderable(_) => {
                Failure::failed("frontmatter.unrenderable", error.to_string())
            }
        }
    }
}

/// The two parts of a document: the frontmatter block, if any, and the body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Split<'a> {
    /// The text between the fences, not including either `---` line or its
    /// terminator. `None` when the input has no opening fence at all.
    pub frontmatter: Option<&'a str>,
    /// Everything after the closing fence's line terminator, or the entire
    /// input when there is no frontmatter. Byte-for-byte identical to the
    /// corresponding slice of `source` — never reflowed, never renormalised.
    pub body: &'a str,
}

/// Separate the frontmatter block from the body.
///
/// No frontmatter is normal, not an error: `Split { frontmatter: None, body:
/// source }`. An opening fence with no matching close is a hard error.
/// # Errors
///
/// Returns [`FrontmatterError::UnterminatedFence`] if an opening fence
/// has no matching close.
pub fn split(source: &str) -> Result<Split<'_>, FrontmatterError> {
    let Some((first_line, after_first_line)) = next_line(source, 0) else {
        // Empty input: nothing to open, so it is all (empty) body.
        return Ok(Split {
            frontmatter: None,
            body: source,
        });
    };

    if first_line != FENCE {
        return Ok(Split {
            frontmatter: None,
            body: source,
        });
    }

    let block_start = after_first_line;
    let mut cursor = block_start;
    loop {
        let Some((line, after_line)) = next_line(source, cursor) else {
            return Err(FrontmatterError::UnterminatedFence { line: 1 });
        };

        if line == FENCE {
            let frontmatter = source.get(block_start..cursor).unwrap_or_default();
            let body = source.get(after_line..).unwrap_or_default();
            return Ok(Split {
                frontmatter: Some(frontmatter),
                body,
            });
        }

        cursor = after_line;
    }
}

/// Split, then deserialize the frontmatter block into `T`.
///
/// No frontmatter and an empty frontmatter block are indistinguishable here —
/// both feed an empty YAML document to the deserializer, which succeeds only if
/// `T` accepts an empty mapping (every field defaultable, or `T` is itself
/// something like a map type).
/// # Errors
///
/// Returns [`FrontmatterError`] if `source`'s frontmatter fence is
/// unterminated, or the block cannot be deserialized into `T`.
pub fn parse<T: DeserializeOwned>(source: &str) -> Result<T, FrontmatterError> {
    let split = split(source)?;
    let block = split.frontmatter.unwrap_or_default();
    serde_saphyr::from_str(block).map_err(FrontmatterError::Invalid)
}

/// Parse frontmatter from `source`, attributing any parse failure to `path` with a `SourceSpan`.
///
/// # Errors
///
/// Returns [`Failure`] if the frontmatter has unterminated fences or invalid YAML.
pub fn parse_at<T: DeserializeOwned>(path: &Utf8Path, source: &str) -> Result<T, Failure> {
    let split = split(source)?;
    let Some(block) = split.frontmatter else {
        return serde_saphyr::from_str("")
            .map_err(|err| Failure::failed("frontmatter.invalid_yaml", err.to_string()));
    };
    serde_saphyr::from_str(block).map_err(|err| {
        let (line, column) = if let Some(loc) = err.location() {
            // Opening fence is on line 1, so the first line of block is line 2 of source
            (
                usize::try_from(loc.line()).unwrap_or(1) + 1,
                usize::try_from(loc.column()).unwrap_or(1),
            )
        } else {
            (2, 1)
        };
        let span = crate::error::SourceSpan::new(
            path.to_path_buf(),
            source,
            line,
            column,
            err.to_string(),
        );
        Failure::failed(
            "frontmatter.invalid_yaml",
            format!("{path}: invalid YAML: {err}"),
        )
        .at(span)
    })
}

/// Re-emit `source` with its frontmatter replaced by `new_frontmatter`.
///
/// The body is untouched, byte-for-byte: whatever followed the original closing
/// fence (or the entire input, if there was no frontmatter) is copied through
/// unchanged, including its line endings and trailing-newline state.
/// # Errors
///
/// Returns [`FrontmatterError`] if `source`'s frontmatter fence is
/// unterminated, or `new_frontmatter` cannot be rendered as YAML.
pub fn replace<T: Serialize>(
    source: &str,
    new_frontmatter: &T,
) -> Result<String, FrontmatterError> {
    let split = split(source)?;
    let yaml = serde_saphyr::to_string(new_frontmatter).map_err(FrontmatterError::Unrenderable)?;

    let mut out = String::with_capacity(yaml.len() + split.body.len() + 8);
    out.push_str(FENCE);
    out.push('\n');
    out.push_str(&yaml);
    if !yaml.ends_with('\n') {
        out.push('\n');
    }
    out.push_str(FENCE);
    out.push('\n');
    out.push_str(split.body);
    Ok(out)
}

/// Set the top-level `key` of `source`'s frontmatter to `value`.
///
/// The other keys keep their lines as written, comments and line endings
/// included. A key that is not there goes at the end of the block, and a
/// document without frontmatter gains one.
/// # Errors
///
/// Returns [`FrontmatterError`] if `source`'s frontmatter fence is
/// unterminated, the block is not a valid mapping, or `value` cannot be
/// rendered as YAML.
pub fn set_key<T: Serialize>(
    source: &str,
    key: &str,
    value: &T,
) -> Result<String, FrontmatterError> {
    edit_key(source, key, &render(&BTreeMap::from([(key, value)]))?)
}

/// Remove the top-level `key` of `source`'s frontmatter; see [`set_key`].
/// # Errors
///
/// Returns [`FrontmatterError`] if `source`'s frontmatter fence is
/// unterminated, or the block is not a valid mapping.
pub fn remove_key(source: &str, key: &str) -> Result<String, FrontmatterError> {
    edit_key(source, key, "")
}

/// `source` with quotes around each value that keeps its header from being
/// YAML: `description: Use when: asked` was meant as one text, and some agents
/// read it that way.
///
/// A header that can be read, or that quotes do not fix, stays as written.
#[must_use]
pub fn repaired(source: &str) -> Cow<'_, str> {
    let Ok(Split {
        frontmatter: Some(block),
        body,
    }) = split(source)
    else {
        return source.into();
    };
    if read_keys(block).is_ok() {
        return source.into();
    }
    let mut edited = String::with_capacity(block.len());
    let mut rest = block;
    for line in block.split_inclusive('\n') {
        edited.push_str(quoted(rest).as_deref().unwrap_or(line));
        rest = rest.get(line.len()..).unwrap_or_default();
    }
    match read_keys(&edited) {
        Ok(_) => with_block(source, &edited, body).into(),
        Err(_) => source.into(),
    }
}

/// The first line of `block` with its value in quotes, or `None` when it starts
/// no top-level key, its value goes on in the next lines, or it is YAML as it is.
fn quoted(block: &str) -> Option<String> {
    let line = block.split_inclusive('\n').next()?;
    let text = line.trim_end();
    let (key, value) = text.split_once(": ")?;
    if key.starts_with([' ', '\t', '-', '#'])
        || key_lines(block, key) != Some((0, line.len()))
        || read_keys(text).is_ok()
    {
        return None;
    }
    let value = render(&Quoted(value.trim())).ok()?;
    Some([key, ": ", value.trim_end(), line.get(text.len()..)?].concat())
}

/// A header whose keys nobody knows in advance.
type Keys = BTreeMap<String, serde_json::Value>;

/// Replace the lines of `key` by `lines`.
///
/// The result is read back before it is trusted: when the header is written in
/// a form where a key has no lines of its own (`{name: a, source: b}`), the
/// block is rendered again from what was read, so no key is lost either way.
fn edit_key(source: &str, key: &str, lines: &str) -> Result<String, FrontmatterError> {
    let split = split(source)?;
    let block = split.frontmatter.unwrap_or_default();
    let mut expected: Keys = read_keys(block)?;
    expected.remove(key);
    expected.extend(read_keys(lines)?);

    let eol = line_ending(source);
    let (from, to) = key_lines(block, key).unwrap_or((block.len(), block.len()));
    let mut edited = [
        block.get(..from).unwrap_or_default(),
        &lines.replace('\n', eol),
        block.get(to..).unwrap_or_default(),
    ]
    .concat();
    if read_keys(&edited).ok().as_ref() != Some(&expected) {
        edited = render(&expected)?.replace('\n', eol);
    }
    Ok(with_block(source, &edited, split.body))
}

/// The line ending `source` opens its frontmatter with.
fn line_ending(source: &str) -> &'static str {
    if source.starts_with("---\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// `body` under the frontmatter `block`, with the line endings of `source`.
fn with_block(source: &str, block: &str, body: &str) -> String {
    let eol = line_ending(source);
    [FENCE, eol, block, FENCE, eol, body].concat()
}

fn read_keys(block: &str) -> Result<Keys, FrontmatterError> {
    if block.trim().is_empty() {
        return Ok(Keys::new());
    }
    serde_saphyr::from_str(block).map_err(FrontmatterError::Invalid)
}

fn render<T: Serialize>(value: &T) -> Result<String, FrontmatterError> {
    serde_saphyr::to_string(value).map_err(FrontmatterError::Unrenderable)
}

/// The byte range `key` takes up in `block`: its own line and the lines its
/// value continues on. Blank lines and comments after the value stay out.
fn key_lines(block: &str, key: &str) -> Option<(usize, usize)> {
    let mut range: Option<(usize, usize)> = None;
    let mut cursor = 0;
    while let Some((line, next)) = next_line(block, cursor) {
        let continues = line.starts_with([' ', '\t', '-']) && !line.trim().is_empty();
        range = match range {
            None if names_key(line, key) => Some((cursor, next)),
            Some((from, _)) if continues => Some((from, next)),
            Some(_) if !line.trim().is_empty() && !line.starts_with('#') => break,
            unchanged => unchanged,
        };
        cursor = next;
    }
    range
}

/// Whether `line` starts the top-level `key`, plain or quoted.
fn names_key(line: &str, key: &str) -> bool {
    ["", "\"", "'"].iter().any(|quote| {
        line.strip_prefix(quote)
            .and_then(|rest| rest.strip_prefix(key))
            .and_then(|rest| rest.strip_prefix(quote))
            .and_then(|rest| rest.trim_start().strip_prefix(':'))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t']))
    })
}

/// A string that is always written in double quotes. A git commit can be all
/// digits, or read like `12e34`: unquoted, another YAML reader makes it a
/// number.
#[derive(Debug, Clone, Copy)]
pub struct Quoted<'a>(pub &'a str);

impl Serialize for Quoted<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde_saphyr::DoubleQuoted(self.0).serialize(serializer)
    }
}

/// Returns `(line, offset_of_next_line)` for the line starting at byte offset
/// `from`, where `line` has its terminator (`\n`, or `\r\n`) stripped, and
/// `offset_of_next_line` points just past that terminator — or past the line
/// itself, if it is the last line and has no terminator.
///
/// `None` means `from` is at or past the end of `source`: there is no line
/// there.
fn next_line(source: &str, from: usize) -> Option<(&str, usize)> {
    let rest = source.get(from..)?;
    if rest.is_empty() {
        return None;
    }

    match rest.find('\n') {
        Some(newline_index) => {
            let raw = rest.get(..newline_index)?;
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            Some((line, from + newline_index + 1))
        }
        None => Some((rest, from + rest.len())),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/infra/frontmatter.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/infra/frontmatter_keys.rs"]
mod key_tests;
