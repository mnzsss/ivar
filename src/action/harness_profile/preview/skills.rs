//! What is at a native skill entry, and whether Ivar's own global skills put
//! it there.

use camino::Utf8Path;

use super::TargetValue;
use crate::infra::hash;
use crate::store::harness_profile::{ProfileAsset, ProfileRevision};
use crate::store::layout::GlobalLayout;

pub(super) fn read(path: &Utf8Path) -> Result<TargetValue, &'static str> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() => path
            .read_link_utf8()
            .map(TargetValue::Link)
            .map_err(|_| "the skill link cannot be read"),
        Ok(_) => Err("a file or folder already holds the skill name"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(TargetValue::Missing),
        Err(_) => Err("the skill entry cannot be inspected"),
    }
}

/// The commit a skill of the revision points at, when it is a pointer.
fn pointer(revision: &ProfileRevision, id: &str) -> Option<String> {
    let Some(ProfileAsset::File { bytes, .. }) =
        revision.assets.get(&format!("skills/{id}/SKILL.md"))
    else {
        return None;
    };
    let header = crate::store::skill::parse_frontmatter(std::str::from_utf8(bytes).ok()?)
        .ok()
        .flatten()?;
    header.source?.sha
}

fn of_skill<'a>(
    revision: &'a ProfileRevision,
    id: &str,
) -> impl Iterator<Item = (String, &'a ProfileAsset)> {
    let prefix = format!("skills/{id}/");
    revision
        .assets
        .iter()
        .filter_map(move |(path, asset)| Some((path.strip_prefix(&prefix)?.to_owned(), asset)))
}

/// Whether installing the skill can bring executable content.
pub(super) fn may_execute(revision: &ProfileRevision, id: &str) -> bool {
    // What a pointer downloads is not known before activation.
    pointer(revision, id).is_some()
        || of_skill(revision, id).any(|(_, asset)| {
            matches!(
                asset,
                ProfileAsset::File {
                    executable: true,
                    ..
                }
            )
        })
}

/// Whether `target` is a link the global skills made to the same content the
/// revision holds.
pub(super) fn installed_by_ivar(
    layout: &GlobalLayout,
    revision: &ProfileRevision,
    id: &str,
    target: &Utf8Path,
) -> bool {
    if let Some(commit) = pointer(revision, id) {
        let recorded = std::fs::read_to_string(layout.download_hash(id, &commit));
        return target == layout.download(id, &commit)
            && recorded.is_ok_and(|recorded| {
                hash::contents(target).is_ok_and(|actual| recorded.lines().next() == Some(&actual))
            });
    }
    target == layout.skill(id) && same_tree(revision, id, target)
}

fn same_tree(revision: &ProfileRevision, id: &str, root: &Utf8Path) -> bool {
    let mut expected = 0;
    let same = of_skill(revision, id).all(|(relative, asset)| {
        expected += 1;
        let path = root.join(relative);
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            return false;
        };
        match asset {
            ProfileAsset::Directory => meta.is_dir(),
            ProfileAsset::Symlink { target } => path
                .read_link_utf8()
                .is_ok_and(|actual| actual.as_str() == target),
            ProfileAsset::File { bytes, executable } => {
                meta.is_file()
                    && is_executable(&meta) == *executable
                    && std::fs::read(&path).is_ok_and(|actual| actual == *bytes)
            }
        }
    });
    same && count(root) == Some(expected)
}

fn count(folder: &Utf8Path) -> Option<usize> {
    let mut total = 0;
    for entry in folder.read_dir_utf8().ok()? {
        let entry = entry.ok()?;
        if hash::LEFT_BY_PROGRAMS.contains(&entry.file_name()) {
            continue;
        }
        total += 1;
        if entry.file_type().ok()?.is_dir() {
            total += count(entry.path())?;
        }
    }
    Some(total)
}

#[cfg(unix)]
fn is_executable(meta: &std::fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    meta.permissions().mode() & 0o100 != 0
}

#[cfg(not(unix))]
fn is_executable(_meta: &std::fs::Metadata) -> bool {
    false
}
