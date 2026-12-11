//! The instruction file at the hall root, delivered outside any session.
//!
//! Codex and Claude Code load the root `AGENTS.md` / `CLAUDE.md` for every
//! session under the hall, so whatever it holds cannot be filtered by a
//! profile. It therefore carries `policy` only: the `ivar:policy` blocks of
//! `HALL.md` plus one pointer line. The rest of `HALL.md` is delivered by the
//! session's view dir, which a profile can filter (see
//! [`deferral::view`](super::deferral::view)).
//!
//! A hall with no policy block is all `policy` until it has one, so its root
//! file stays the whole `HALL.md` (a symlink, as before).
//!
//! Pure: the caller reads and writes the files.

use super::policy;

/// First line of a generated root file: ivar manages it, and it derives from
/// `HALL.md`. A root file without this line is the user's.
pub const GENERATED_MARKER: &str = "<!-- ivar:generated derived_from=\"HALL.md\" -->";

/// The one line that says where the rest of the instructions are.
pub const POINTER: &str = "The rest of the hall instructions is delivered inside an ivar \
session and lives in `HALL.md`.";

/// What the root instruction file should be for a given `HALL.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootFile {
    /// No policy block: the file is the whole `HALL.md` (a symlink to it).
    Full,
    /// The policy blocks and the pointer, as a generated file.
    Generated(String),
    /// The markers of `HALL.md` are invalid: leave the root file alone.
    Invalid,
}

/// The `ivar:policy` blocks of `hall`, each followed by a blank line. `None`
/// when `hall` has no valid policy block.
#[must_use]
pub fn policy_blocks(hall: &str) -> Option<String> {
    if policy::validate(hall).is_err() {
        return None;
    }
    let blocks = policy::scan(hall).policy;
    if blocks.is_empty() {
        return None;
    }
    let mut out = String::new();
    for block in blocks {
        out.push_str(hall.get(block.bytes).unwrap_or_default());
        out.push_str("\n\n");
    }
    Some(out)
}

/// The root file `hall` calls for.
#[must_use]
pub fn root_file(hall: &str) -> RootFile {
    if policy::validate(hall).is_err() {
        return RootFile::Invalid;
    }
    let Some(blocks) = policy_blocks(hall) else {
        return RootFile::Full;
    };
    let mut out = format!("{GENERATED_MARKER}\n\n{blocks}");
    out.push_str(POINTER);
    out.push('\n');
    RootFile::Generated(out)
}

/// Whether `text` is a root file ivar generated.
#[must_use]
pub fn is_generated(text: &str) -> bool {
    text.lines().next() == Some(GENERATED_MARKER)
}
