//! The canonical hall instructions and every provider's root alias: the sole
//! owner of the managed block in `HALL.md` and of the alias symlinks at the
//! hall root.
//!
//! # The canonical file
//!
//! `HALL.md` is the only editable, committed source of standing hall
//! instructions. It belongs to the user; `ivar` owns exactly the bytes between
//! [`MANAGED_START`] and [`MANAGED_END`] and nothing else:
//!
//! - file absent → create it holding only the block
//! - markers present → replace what is between them, byte for byte
//! - markers absent → prepend the block, keeping every existing byte after it
//! - file present but not a regular file → a typed [`Change::Conflict`], never
//!   a rewrite
//!
//! Rewriting the file wholesale would be the same silent-overwrite bug `init`
//! refuses to commit against `ivar.json`, on a file people care about more.
//!
//! # The aliases
//!
//! Each enabled provider's root alias — `CLAUDE.md` for Claude Code,
//! `AGENTS.md` for OpenCode — must be a **relative symlink to `HALL.md`**.
//! Aliases are never sources and never workflow edit targets; sessions read
//! `HALL.md` directly.
//!
//! # Policy-only root files
//!
//! A session runs under the hall root, and both Claude Code and Codex load the
//! root instruction file of every parent directory, so a profile cannot filter
//! what the root file holds. When `HALL.md` has an `ivar:policy` block the root
//! alias is therefore a **generated regular file** (first line
//! [`GENERATED_MARKER`](crate::domain::context::root_file::GENERATED_MARKER),
//! derived from `HALL.md`) holding the policy blocks and a pointer line; the
//! rest is delivered by the session's view dir. Without a policy block, all of
//! `HALL.md` is policy and the alias stays the symlink. Removing the block
//! restores the symlink. A regular alias without the marker is the user's and
//! is preserved as before.
//!
//! For an **enabled** provider, a regular alias file is never moved,
//! overwritten, or deleted automatically — even when it is the sole legacy
//! file. It is preserved byte for byte and reported as a conflict so the human
//! can consolidate it. A broken or wrong-target symlink is atomically replaced.
//!
//! For a **disabled** provider (absent from `providers.available`), the alias
//! path is entirely Ivar-managed: any entry there — including a regular file —
//! is removed. This is a deliberately destructive exception to adoption
//! safety; it never removes `HALL.md` itself.
//!
//! # Layering
//!
//! This module is in `harness`, which may not import `store` — paths arrive
//! here already computed by [`crate::store::layout`]. Callers build
//! [`Alias`]es from `Layout::instruction_alias` and hand in the canonical path
//! from `Layout::hall_instructions`; `infra::fs` performs the I/O.
//!
//! # Reference
//!
//! `packages/bifrost/src/lib/provider-config.ts` in the private monorepo, read
//! for the marker mechanic and the three placement cases, which it got right.
//! The block's *content* is not ported: it advertised commands that belong to a
//! different product surface.

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::context::root_file::{self, RootFile};
use crate::domain::provider::Provider;
use crate::error::{Failure, FixAction};
use crate::infra::fs;

mod block;
mod inspect;

pub use block::build_block;
pub use inspect::inspect;

/// Opens the region of the canonical instruction file `ivar` owns.
pub const MANAGED_START: &str = "<!-- ivar:managed:start -->";

/// Closes the region of the canonical instruction file `ivar` owns.
pub const MANAGED_END: &str = "<!-- ivar:managed:end -->";

/// The canonical root instruction filename and the relative target every
/// enabled provider alias must point at.
pub const CANONICAL_FILE: &str = "HALL.md";

/// What [`reconcile`] did to one root instruction entry.
///
/// Four of the states are what [`materialise`] reports; [`Change::Conflict`] is
/// the fifth, the case where the entry exists in a shape `ivar` must not
/// touch — a non-regular `HALL.md`, or an enabled provider's regular alias.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// The file did not exist and now does.
    Created,
    /// The file existed and its managed block (or symlink target) changed.
    Updated,
    /// The file was taken away.
    Removed,
    /// The file was already exactly right.
    Unchanged,
    /// The entry exists in a shape `ivar` must not touch; nothing was written.
    Conflict,
    /// `HALL.md` has invalid `ivar:policy` / `ivar:managed` markers; nothing was
    /// written. Like [`Change::Conflict`], but the fix is editing the markers.
    InvalidMarkers,
}

/// One root instruction entry's fate during a reconciliation pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The path the entry is about — `HALL.md` or a provider alias.
    pub path: Utf8PathBuf,
    /// What happened to it.
    pub change: Change,
    /// Anything worth saying beyond the change — why an entry conflicted.
    pub detail: Option<String>,
}

/// One root alias's place in the reconciliation: which providers own it,
/// where it lives, and whether any of its owning providers are available.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alias {
    /// The alias path — `Layout::instruction_alias`'s answer.
    pub path: Utf8PathBuf,
    /// The providers sharing ownership of this alias.
    pub owners: Vec<Provider>,
    /// Whether at least one owning provider is in `providers.available`.
    pub enabled: bool,
}

/// The state of one root instruction entry as inspection found it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Integrity {
    /// The entry is exactly as it should be.
    Current,
    /// The entry is absent.
    Missing,
    /// The canonical file exists but is not a regular file.
    NotRegular,
    /// The canonical file has no managed block.
    ManagedBlockMissing,
    /// The canonical file's managed block differs from the manifest.
    ManagedBlockStale,
    /// An enabled provider's alias is a regular file.
    AliasIsRegular,
    /// An enabled provider's alias is a symlink whose target does not exist.
    AliasBroken,
    /// An enabled provider's alias points somewhere other than `HALL.md`.
    AliasWrongTarget,
    /// A disabled provider's alias still has an entry at its path.
    DisabledAliasPresent,
    /// An enabled provider's alias is not what `HALL.md`'s policy blocks call
    /// for: a stale generated file, a symlink where a generated file belongs,
    /// or a generated file where the symlink belongs.
    AliasGeneratedStale,
}

/// One root instruction entry's state for `ivar doctor`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inspection {
    /// The path this inspection is about.
    pub path: Utf8PathBuf,
    /// How the entry's integrity compares with its target state.
    pub integrity: Integrity,
}

/// Put `block` into the instruction file at `path`, touching nothing else.
///
/// See the module doc comment for the three placement cases and why the file's
/// other bytes are never rewritten. A file that is not regular (a directory,
/// a symlink) is *not* this function's decision — [`reconcile`] refuses those
/// as conflicts before materialisation is ever reached.
///
/// # Errors
///
/// Returns [`Error`] if `path` cannot be read or written.
pub fn materialise(path: &Utf8Path, block: &str) -> Result<Change, Error> {
    let Some(existing) = read(path)? else {
        write(path, &format!("{block}\n"))?;
        return Ok(Change::Created);
    };

    match locate(&existing) {
        Some(span) => {
            let current = existing.get(span.clone()).unwrap_or_default();
            if current == block {
                return Ok(Change::Unchanged);
            }
            let before = existing.get(..span.start).unwrap_or_default();
            let after = existing.get(span.end..).unwrap_or_default();
            write(path, &format!("{before}{block}{after}"))?;
            Ok(Change::Updated)
        }
        None => {
            // No markers: the user's file predates this hall, or someone
            // deleted the block. Prepend rather than append — an instruction
            // file is read top-down, and what the directory *is* belongs before
            // what to do in it. Every existing byte survives.
            write(path, &format!("{block}\n\n{existing}"))?;
            Ok(Change::Updated)
        }
    }
}

/// Take the managed block out of the instruction file at `path`.
///
/// Deletes the file only when the block was the entire content — a file the
/// user has written in is left in place, minus the block. Absent file, or a
/// file with no block, is [`Change::Unchanged`].
///
/// # Errors
///
/// Returns [`Error`] if `path` cannot be read, written, or removed.
pub fn remove(path: &Utf8Path) -> Result<Change, Error> {
    let Some(existing) = read(path)? else {
        return Ok(Change::Unchanged);
    };

    let Some(span) = locate(&existing) else {
        return Ok(Change::Unchanged);
    };

    let before = existing.get(..span.start).unwrap_or_default();
    let after = existing.get(span.end..).unwrap_or_default();
    let stripped = format!("{before}{after}");

    if stripped.trim().is_empty() {
        fs::remove_file(path).map_err(|source| Error::Io {
            path: path.to_path_buf(),
            source,
        })?;
        return Ok(Change::Removed);
    }

    write(path, &format!("{}\n", stripped.trim()))?;
    Ok(Change::Removed)
}

/// Reconcile the canonical `HALL.md` and every provider root alias in one
/// pass: process the canonical file once, then each [`Alias`] in order.
///
/// `canonical` is `Layout::hall_instructions`'s answer; `block` is the
/// manifest-derived managed block; `aliases` carries each provider's alias
/// path and enabled state. The canonical file is never removed and never
/// rewritten wholesale — only its managed block is ever replaced — and an
/// enabled provider's regular alias is preserved byte for byte.
///
/// `hall_is_git` picks the wording of the conflict's follow-up: a hall that is
/// not in a git work tree has no diff to review.
///
/// # Errors
///
/// Returns [`Error`] if the canonical file or any alias cannot be read or
/// written.
pub fn reconcile(
    canonical: &Utf8Path,
    block: &str,
    aliases: &[Alias],
    hall_is_git: bool,
) -> Result<Vec<Entry>, Error> {
    let mut entries = vec![reconcile_canonical(canonical, block)?];
    entries.extend(reconcile_aliases(canonical, aliases, hall_is_git)?);
    Ok(entries)
}

/// Reconcile only the provider root aliases, leaving `HALL.md` alone. Used
/// when the canonical file must not be rewritten (its markers are invalid).
///
/// # Errors
///
/// Returns [`Error`] if any alias cannot be read or written.
pub fn reconcile_aliases(
    canonical: &Utf8Path,
    aliases: &[Alias],
    hall_is_git: bool,
) -> Result<Vec<Entry>, Error> {
    let desired = desired_root(canonical)?;
    aliases
        .iter()
        .map(|alias| reconcile_alias(alias, &desired, hall_is_git))
        .collect()
}

/// What the root alias should be, read from the canonical file as it is now.
/// A canonical file that is absent or not regular calls for the symlink.
fn desired_root(canonical: &Utf8Path) -> Result<RootFile, Error> {
    match entry_kind(canonical)? {
        EntryKind::Regular => {
            Ok(read(canonical)?.map_or(RootFile::Full, |text| root_file::root_file(&text)))
        }
        _ => Ok(RootFile::Full),
    }
}

/// The text of `path` when it is a regular, readable ivar-generated root file.
fn generated_text(path: &Utf8Path) -> Option<String> {
    read(path)
        .ok()
        .flatten()
        .filter(|text| root_file::is_generated(text))
}

/// Reconcile `HALL.md` itself. See [`reconcile`] for the placement rules.
fn reconcile_canonical(path: &Utf8Path, block: &str) -> Result<Entry, Error> {
    match entry_kind(path)? {
        // A symlink or any non-regular entry at the canonical path is a typed
        // conflict: rewriting through it — or over it — could clobber a
        // directory or another file the user pointed at.
        EntryKind::Symlink(_) => Ok(conflict(
            path,
            "`HALL.md` is a symlink; the canonical instructions must be a \
             regular file — replace it with one, then run `ivar sync`",
        )),
        EntryKind::NonRegular => Ok(conflict(
            path,
            "`HALL.md` exists but is not a regular file; make it a regular \
                 file, then run `ivar sync`",
        )),
        _ => {
            let change = materialise(path, block)?;
            Ok(Entry {
                path: path.to_path_buf(),
                change,
                detail: None,
            })
        }
    }
}

/// Reconcile one provider alias. See the module doc for the enabled/disabled
/// rules; the destructive disabled-provider case never touches `HALL.md`.
fn reconcile_alias(alias: &Alias, desired: &RootFile, hall_is_git: bool) -> Result<Entry, Error> {
    let path = &alias.path;
    let name = path.file_name().unwrap_or("alias").to_owned();
    let target = Utf8Path::new(CANONICAL_FILE);
    let kind = entry_kind(path)?;

    if alias.enabled {
        match (desired, &kind) {
            // A symlink that does not point at `HALL.md` is the user's: it is
            // reported, never overwritten with generated content.
            (RootFile::Generated(_), EntryKind::Symlink(current))
                if current.as_str() != CANONICAL_FILE =>
            {
                return Ok(foreign_symlink(path, &name, current));
            }
            (RootFile::Generated(content), EntryKind::Absent | EntryKind::Symlink(_)) => {
                return write_generated(path, &name, content, &kind);
            }
            (RootFile::Generated(content), EntryKind::Regular) => {
                if let Some(existing) = generated_text(path) {
                    if existing == *content {
                        return Ok(unchanged(path));
                    }
                    write(path, content)?;
                    return Ok(Entry {
                        path: path.clone(),
                        change: Change::Updated,
                        detail: None,
                    });
                }
            }
            (RootFile::Full, EntryKind::Regular) if generated_text(path).is_some() => {
                // The policy block is gone: all of `HALL.md` is policy again.
                fs::replace_symlink(target, path).map_err(|source| io_error(path, source))?;
                return Ok(Entry {
                    path: path.clone(),
                    change: Change::Updated,
                    detail: Some(format!(
                        "`{name}` is a relative symlink to `HALL.md` again: it has no policy block"
                    )),
                });
            }
            // Invalid markers: leave a generated file as it is.
            (RootFile::Invalid, EntryKind::Regular) if generated_text(path).is_some() => {
                return Ok(unchanged(path));
            }
            _ => {}
        }
    }

    match (kind, alias.enabled) {
        (EntryKind::Absent, true) => {
            fs::create_symlink(target, path).map_err(|source| io_error(path, source))?;
            Ok(Entry {
                path: path.clone(),
                change: Change::Created,
                detail: None,
            })
        }
        (EntryKind::Absent, false) => Ok(Entry {
            path: path.clone(),
            change: Change::Unchanged,
            detail: None,
        }),
        (EntryKind::Regular | EntryKind::NonRegular, true) => {
            let follow_up = if hall_is_git {
                "run `ivar sync`, and review the git diff"
            } else {
                "then run `ivar sync`"
            };
            Ok(conflict(
                path,
                &format!(
                    "`{name}` is a regular file and was preserved; consolidate its \
                     instructions into `HALL.md`, remove it, {follow_up}"
                ),
            ))
        }
        (EntryKind::Regular | EntryKind::NonRegular, false) => remove_alias_entry(alias),
        (EntryKind::Symlink(current), true) => {
            if current.as_str() == CANONICAL_FILE {
                Ok(Entry {
                    path: path.clone(),
                    change: Change::Unchanged,
                    detail: None,
                })
            } else {
                fs::replace_symlink_if_changed(target, path)
                    .map_err(|source| io_error(path, source))?;
                Ok(Entry {
                    path: path.clone(),
                    change: Change::Updated,
                    detail: Some(format!(
                        "`{name}` pointed at `{current}`; now a relative symlink to `HALL.md`"
                    )),
                })
            }
        }
        (EntryKind::Symlink(_), false) => remove_alias_entry(alias),
    }
}

/// Write the generated root file over an absent alias or one linked to `HALL.md`.
fn write_generated(
    path: &Utf8Path,
    name: &str,
    content: &str,
    kind: &EntryKind,
) -> Result<Entry, Error> {
    let linked = matches!(kind, EntryKind::Symlink(_));
    write(path, content)?;
    Ok(Entry {
        path: path.to_path_buf(),
        change: if linked {
            Change::Updated
        } else {
            Change::Created
        },
        detail: linked.then(|| format!("`{name}` now holds only the policy of `HALL.md`")),
    })
}

/// A symlink the user pointed somewhere other than `HALL.md`: preserved.
fn foreign_symlink(path: &Utf8Path, name: &str, current: &Utf8Path) -> Entry {
    conflict(
        path,
        &format!(
            "`{name}` is a symlink to `{current}`, not `HALL.md`, and was \
             preserved; remove it, then run `ivar sync`"
        ),
    )
}

fn unchanged(path: &Utf8Path) -> Entry {
    Entry {
        path: path.to_path_buf(),
        change: Change::Unchanged,
        detail: None,
    }
}

/// The disabled-provider rule: remove alias when no owner is available.
fn remove_alias_entry(alias: &Alias) -> Result<Entry, Error> {
    let path = &alias.path;
    let name = path.file_name().unwrap_or("alias").to_owned();
    fs::remove_file(path).map_err(|source| io_error(path, source))?;
    let owners = alias
        .owners
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    Ok(Entry {
        path: path.clone(),
        change: Change::Removed,
        detail: Some(format!(
            "removed `{name}` because no owner ({owners}) is available"
        )),
    })
}

/// A conflict entry: nothing was written to `path`, and `detail` says why.
fn conflict(path: &Utf8Path, detail: &str) -> Entry {
    Entry {
        path: path.to_path_buf(),
        change: Change::Conflict,
        detail: Some(detail.to_owned()),
    }
}

/// The filesystem shape each reconciliation branch needs to distinguish. This
/// centralises the `read_symlink`/regular-file interpretation so reconciliation
/// and inspection share one definition of a root instruction entry.
enum EntryKind {
    Absent,
    Symlink(Utf8PathBuf),
    Regular,
    NonRegular,
}

fn entry_kind(path: &Utf8Path) -> Result<EntryKind, Error> {
    match fs::read_symlink(path).map_err(|source| io_error(path, source))? {
        fs::SymlinkTarget::Absent => Ok(EntryKind::Absent),
        fs::SymlinkTarget::Target(target) => Ok(EntryKind::Symlink(target)),
        fs::SymlinkTarget::NotASymlink => {
            if fs::is_file(path).map_err(|source| io_error(path, source))? {
                Ok(EntryKind::Regular)
            } else {
                Ok(EntryKind::NonRegular)
            }
        }
    }
}

/// The byte range the managed block occupies in `content`, markers included.
///
/// `None` when the markers are absent, or when the end marker precedes the
/// start — a half-truncated block is treated as no block rather than as a
/// region to splice, because splicing on a reversed range would eat whatever
/// sits between them, which is the user's text.
fn locate(content: &str) -> Option<std::ops::Range<usize>> {
    let start = content.find(MANAGED_START)?;
    let end = content.find(MANAGED_END)?;
    if end < start {
        return None;
    }
    Some(start..end + MANAGED_END.len())
}

fn read(path: &Utf8Path) -> Result<Option<String>, Error> {
    fs::read_text(path).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn write(path: &Utf8Path, contents: &str) -> Result<(), Error> {
    fs::write_atomic(path, contents.as_bytes()).map_err(|source| Error::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn io_error(path: &Utf8Path, source: fs::Error) -> Error {
    Error::Io {
        path: path.to_path_buf(),
        source,
    }
}

/// Everything that can go wrong maintaining the canonical instructions or an
/// alias: the file would not read or write.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not update the instruction file `{path}`")]
    Io {
        path: camino::Utf8PathBuf,
        #[source]
        source: fs::Error,
    },
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        let Error::Io { path, source } = error;
        // The wrapped `fs::Error` already carries a code and a fix action for
        // the mechanical cause; this only adds which file it was about, which
        // the fs layer cannot know.
        let failure: Failure = source.into();
        failure.fix(FixAction::safe(
            "harness.check_instruction_file",
            format!("Check that `{path}` is writable, then run `ivar sync` again."),
        ))
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/harness/config/instructions/mod.rs"]
mod tests;
