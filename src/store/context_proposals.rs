//! The context optimiser's proposal files: `.ivar/context/proposals/<id>.json`,
//! and the `backup/<id>/` copies an apply makes before it replaces a file.
//!
//! Hall-local and gitignored by `.ivar/*`. The files are an index of what the
//! optimiser proposed, not workspace state: deleting them loses no content.

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::context::proposal::{Layer, Proposal};
use crate::error::Failure;
use crate::infra::{fs, json};
use crate::store::layout::Layout;

const BACKUP_DIR: &str = "backup";

/// Whether `id` is what [`crate::domain::context::proposal::proposal_id`]
/// makes: 12 lowercase hex characters. Checked before an id names a path.
#[must_use]
pub fn is_valid_id(id: &str) -> bool {
    id.len() == 12
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[must_use]
pub fn path_of(layout: &Layout, id: &str) -> Utf8PathBuf {
    layout.context_proposals_dir().join(format!("{id}.json"))
}

/// `proposals/backup/<id>/<relative path>`: where an apply keeps the original.
#[must_use]
pub fn backup_path(layout: &Layout, id: &str, relative: &str) -> Utf8PathBuf {
    layout
        .context_proposals_dir()
        .join(BACKUP_DIR)
        .join(id)
        .join(relative)
}

/// Every stored proposal that parses, ordered by id. A file that does not
/// parse is skipped here and named in the second value.
///
/// # Errors
///
/// When the directory cannot be read.
pub fn list(layout: &Layout) -> Result<(Vec<Proposal>, Vec<Utf8PathBuf>), Failure> {
    let dir = layout.context_proposals_dir();
    if !fs::is_dir(&dir)? {
        return Ok((Vec::new(), Vec::new()));
    }
    let (mut found, mut unreadable) = (Vec::new(), Vec::new());
    for path in fs::read_dir(&dir)? {
        if path.extension() != Some("json") {
            continue;
        }
        match json::read::<Proposal>(&path) {
            Ok(Some(proposal)) => found.push(proposal),
            _ => unreadable.push(path),
        }
    }
    found.sort_by(|a, b| a.id.cmp(&b.id));
    Ok((found, unreadable))
}

/// One stored proposal.
///
/// # Errors
///
/// When the file cannot be read or parsed.
pub fn read(layout: &Layout, id: &str) -> Result<Option<Proposal>, Failure> {
    Ok(json::read::<Proposal>(&path_of(layout, id))?)
}

/// Write (or rewrite) one proposal.
///
/// # Errors
///
/// When the file cannot be written.
pub fn write(layout: &Layout, proposal: &Proposal) -> Result<(), Failure> {
    json::write_canonical(&path_of(layout, &proposal.id), proposal)?;
    Ok(())
}

/// Replace the stored deterministic proposals with `fresh`. Semantic
/// proposals are never touched.
///
/// # Errors
///
/// When a file cannot be removed or written.
pub fn replace_deterministic(layout: &Layout, fresh: &[Proposal]) -> Result<(), Failure> {
    let (stored, _) = list(layout)?;
    for old in stored.iter().filter(|p| p.layer == Layer::Deterministic) {
        fs::remove_file(&path_of(layout, &old.id))?;
    }
    for proposal in fresh {
        write(layout, proposal)?;
    }
    Ok(())
}

/// Replace the stored semantic proposals with `fresh`. A stored one `keep`
/// accepts stays. Deterministic proposals are never touched.
///
/// # Errors
///
/// When a file cannot be removed or written.
pub fn replace_semantic(
    layout: &Layout,
    fresh: &[Proposal],
    keep: &dyn Fn(&Proposal) -> bool,
) -> Result<(), Failure> {
    let (stored, _) = list(layout)?;
    // Write the new ones first: a failed write leaves the old ones in place.
    for proposal in fresh {
        write(layout, proposal)?;
    }
    for old in stored
        .iter()
        .filter(|p| p.layer == Layer::Semantic && !fresh.iter().any(|f| f.id == p.id) && !keep(p))
    {
        fs::remove_file(&path_of(layout, &old.id))?;
    }
    Ok(())
}

/// Delete the whole proposals directory, backups included. Returns how many
/// proposals it held.
///
/// # Errors
///
/// When the directory cannot be removed.
pub fn forget(layout: &Layout) -> Result<usize, Failure> {
    let dir = layout.context_proposals_dir();
    let (stored, unreadable) = list(layout)?;
    fs::remove_path(&dir)?;
    // `.ivar/context/` is ours alone; drop it when it is left empty.
    if let Some(parent) = dir.parent() {
        let _ = fs::remove_empty_dir(parent);
    }
    Ok(stored.len() + unreadable.len())
}

/// Copy `source` to its backup location.
///
/// # Errors
///
/// When the file cannot be read or the copy cannot be written.
pub fn back_up(
    layout: &Layout,
    id: &str,
    relative: &str,
    source: &Utf8Path,
) -> Result<Utf8PathBuf, Failure> {
    let target = backup_path(layout, id, relative);
    if let Some(bytes) = fs::read_bytes(source)? {
        if let Some(parent) = target.parent() {
            fs::ensure_dir(parent)?;
        }
        fs::write_atomic(&target, &bytes)?;
    }
    Ok(target)
}
