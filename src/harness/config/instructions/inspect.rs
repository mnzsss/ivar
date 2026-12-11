use camino::Utf8Path;

use super::{
    Alias, CANONICAL_FILE, EntryKind, Error, Inspection, Integrity, desired_root, entry_kind,
    generated_text, io_error, locate, read,
};
use crate::domain::context::root_file::RootFile;
use crate::infra::fs;

/// Report every root instruction entry's integrity in one pass: the canonical
/// file, then each alias. `block` is the expected managed-block bytes, used to
/// judge the canonical file's block current or stale.
///
/// # Errors
///
/// Returns [`Error`] if the canonical file or any alias cannot be read or
/// written.
pub fn inspect(
    canonical: &Utf8Path,
    block: &str,
    aliases: &[Alias],
) -> Result<Vec<Inspection>, Error> {
    let mut inspections = Vec::new();
    inspections.push(inspect_canonical(canonical, block)?);
    let desired = desired_root(canonical)?;
    for alias in aliases {
        inspections.push(inspect_alias(alias, &desired)?);
    }
    Ok(inspections)
}

/// Inspect the canonical file. `Current` means a regular file whose managed
/// block matches `block` exactly.
fn inspect_canonical(path: &Utf8Path, block: &str) -> Result<Inspection, Error> {
    let integrity = match entry_kind(path)? {
        EntryKind::Absent => Integrity::Missing,
        EntryKind::Symlink(_) | EntryKind::NonRegular => Integrity::NotRegular,
        EntryKind::Regular => match read(path)? {
            None => Integrity::Missing,
            Some(content) => match locate(&content) {
                None => Integrity::ManagedBlockMissing,
                Some(span) => {
                    let current = content.get(span).unwrap_or_default();
                    if current == block {
                        Integrity::Current
                    } else {
                        Integrity::ManagedBlockStale
                    }
                }
            },
        },
    };
    Ok(Inspection {
        path: path.to_path_buf(),
        integrity,
    })
}

/// Inspect one provider alias. A disabled provider's remaining entry —
/// whatever it is — is [`Integrity::DisabledAliasPresent`].
fn inspect_alias(alias: &Alias, desired: &RootFile) -> Result<Inspection, Error> {
    let path = &alias.path;
    let kind = entry_kind(path)?;
    if alias.enabled {
        let generated = matches!(kind, EntryKind::Regular)
            .then(|| generated_text(path))
            .flatten();
        let integrity = match (desired, &kind, generated) {
            (RootFile::Generated(content), EntryKind::Regular, Some(existing)) => {
                Some(if existing == *content {
                    Integrity::Current
                } else {
                    Integrity::AliasGeneratedStale
                })
            }
            // Only a symlink to `HALL.md` is converted; a foreign one falls
            // through to the wrong-target / broken findings below.
            (RootFile::Generated(_), EntryKind::Symlink(current), _)
                if current.as_str() == CANONICAL_FILE =>
            {
                Some(Integrity::AliasGeneratedStale)
            }
            (RootFile::Full, EntryKind::Regular, Some(_)) => Some(Integrity::AliasGeneratedStale),
            (RootFile::Invalid, EntryKind::Regular, Some(_)) => Some(Integrity::Current),
            _ => None,
        };
        if let Some(integrity) = integrity {
            return Ok(Inspection {
                path: path.clone(),
                integrity,
            });
        }
    }
    let integrity = match (kind, alias.enabled) {
        (EntryKind::Absent, true) => Integrity::Missing,
        (EntryKind::Absent, false) => Integrity::Current,
        (EntryKind::Regular | EntryKind::NonRegular, true) => Integrity::AliasIsRegular,
        (EntryKind::Regular | EntryKind::NonRegular, false) => Integrity::DisabledAliasPresent,
        (EntryKind::Symlink(current), true) => {
            if current.as_str() == CANONICAL_FILE {
                Integrity::Current
            } else {
                // Broken vs wrong target: does the target resolve to anything?
                let resolved = path
                    .parent()
                    .map(|parent| parent.join(&current))
                    .unwrap_or(current);
                match fs::exists(&resolved).map_err(|source| io_error(path, source))? {
                    true => Integrity::AliasWrongTarget,
                    false => Integrity::AliasBroken,
                }
            }
        }
        (EntryKind::Symlink(_), false) => Integrity::DisabledAliasPresent,
    };
    Ok(Inspection {
        path: path.clone(),
        integrity,
    })
}
