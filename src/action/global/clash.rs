//! Whether a change that arrives would take something from this machine.

use std::collections::BTreeSet;

use camino::{Utf8Path, Utf8PathBuf};

use crate::error::Failure;
use crate::git::linked;
use crate::git::{self, Git};
use crate::infra::fs;
use crate::store::skill::parse_frontmatter;

use super::commit::tracked_at_head;
use super::instructions::PATH;
use super::sync::{Skills, skill_of, skills_at};
use super::{Global, conflict};

/// Refuse a skill of `theirs` that would land in a repository of this machine,
/// which git neither commits nor looks into.
pub(super) fn repository_in_the_way(
    global: &Global,
    repo: &Utf8Path,
    theirs: &str,
) -> Result<(), Failure> {
    let kept = global.kept_here(&tracked_at_head(repo)?)?;
    if kept.is_empty() {
        return Ok(());
    }
    let arriving = skills_at(repo, Some(theirs))?;
    let mut names = Vec::new();
    for name in kept.keys() {
        // `skills` is the key of the whole folder, not the name of a skill.
        if name == "skills" && kept.get(name) == Some(&global.layout.skills()) {
            if !arriving.is_empty() {
                names.push(Utf8PathBuf::from("skills"));
            }
        } else if same_folder(global, name, &arriving)? {
            names.push(Utf8PathBuf::from("skills").join(name));
        }
    }
    if names.is_empty() {
        return Ok(());
    }
    let names = names.iter().map(Utf8PathBuf::as_path).collect::<Vec<_>>();
    Err(conflict::repository_in_the_way(&names, repo.as_str()))
}

fn same_folder(global: &Global, name: &str, arriving: &Skills) -> Result<bool, Failure> {
    if arriving.contains_key(name) {
        return Ok(true);
    }
    // The disk decides: not every one tells upper from lower case.
    let mine = global.layout.skill(name);
    for other in arriving.keys() {
        if fs::is_same_entry(&mine, &global.layout.skill(other))? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The skills `to` brought a file to since `from`, or changed one of. A `.env`
/// does not count: no sync sends one, and no command of a conflict touches it.
fn brought(repo: &Utf8Path, from: &str, to: &str) -> Result<BTreeSet<String>, Failure> {
    Ok(linked::brought(repo, from, to)?
        .iter()
        .filter(|path| !is_env(path))
        .filter_map(|path| skill_of(path).map(str::to_owned))
        .collect())
}

pub(super) fn is_env(path: &Utf8Path) -> bool {
    path.file_name() == Some(".env")
}

/// What the commands of a conflict have to know of the `.env` files.
#[derive(Debug, Default)]
pub(super) struct Env {
    /// Those in the commit of this machine that are on this disk. Their entry
    /// in git stays with the repository's version, so that the sync after it
    /// still updates or deletes one that nobody changed.
    pub(super) here: Vec<Utf8PathBuf>,
    /// The skills this machine still has. Bringing one back leaves every `.env`
    /// in it: what arrived since is not in the commit of this machine, and
    /// would be removed from the repository by the next sync.
    pub(super) kept: Vec<String>,
    /// The skills this machine removed, and those the repository removed.
    pub(super) removed_here: Vec<String>,
    pub(super) removed_there: Vec<String>,
    /// Those of `kept` in the commit of this machine that are not on this
    /// disk, to bring back by name.
    pub(super) missing: Vec<Utf8PathBuf>,
}

/// The [`Env`] of the skills of `paths`.
pub(super) fn env_of(
    repo: &Utf8Path,
    ours: &str,
    theirs: &str,
    paths: &[Utf8PathBuf],
) -> Result<Env, Failure> {
    let ids = paths
        .iter()
        .filter_map(|path| skill_of(path))
        .collect::<BTreeSet<_>>();
    let of_these =
        |file: &Utf8PathBuf| is_env(file) && skill_of(file).is_some_and(|id| ids.contains(id));
    // An error means a folder of the path became a file: it is not there.
    let on_disk = |file: &Utf8PathBuf| matches!(fs::entry_id(&repo.join(file)), Ok(Some(_)));
    let our_skills = skills_at(repo, Some(ours))?;
    let removed = |commit: &str| -> Result<Vec<String>, Failure> {
        // Hidden folders too: one that is there was not removed.
        let folders = linked::folders(repo, commit, "skills")?;
        Ok(ids
            .iter()
            .filter(|id| !folders.contains_key(**id))
            .map(|id| (*id).to_owned())
            .collect())
    };
    let (here, gone): (Vec<_>, Vec<_>) = linked::files(repo, ours)?
        .into_iter()
        .filter(of_these)
        .partition(on_disk);
    Ok(Env {
        here,
        removed_here: removed(ours)?,
        removed_there: removed(theirs)?,
        kept: ids
            .iter()
            .filter(|id| our_skills.contains_key(**id))
            .map(|id| (*id).to_owned())
            .collect(),
        missing: gone
            .into_iter()
            .filter(|file| skill_of(file).is_some_and(|id| our_skills.contains_key(id)))
            .collect(),
    })
}

/// The `.env` files of `theirs` that a merge would take out of the repository
/// though nobody asked for that. No sync commits the text of a `.env`, so one
/// that a command of a conflict brought back, or that was moved away to let a
/// new one arrive, reads in the commits of this machine as removed.
pub(super) fn env_to_keep(
    repo: &Utf8Path,
    common: &str,
    ours: &str,
    theirs: &str,
) -> Result<Vec<Utf8PathBuf>, Failure> {
    let our_skills = skills_at(repo, Some(ours))?;
    let our_files = linked::files(repo, ours)?;
    let changed = linked::brought(repo, common, theirs)?;
    let indexed = linked::indexed(repo)?;
    let unlike = linked::unlike_index(repo, theirs)?;
    Ok(linked::files(repo, theirs)?
        .into_iter()
        .filter(|file| {
            is_env(file)
                && skill_of(file).is_some_and(|id| our_skills.contains_key(id))
                && !our_files
                    .iter()
                    .any(|mine| mine.starts_with(file) || file.starts_with(mine))
                && (changed.contains(file) || indexed.contains(file) && !unlike.contains(file))
        })
        .collect())
}

/// Between machines that never synced, the skills of both where this one has
/// what the repository lacks, and the instructions when both have them and they
/// differ. A first sync that was cut short has no such file.
pub(super) fn never_synced(
    repo: &Utf8Path,
    ours: &str,
    theirs: &str,
) -> Result<Vec<Utf8PathBuf>, Failure> {
    let remote = skills_at(repo, Some(theirs))?;
    let mut paths = brought(repo, theirs, ours)?
        .into_iter()
        .filter(|id| remote.contains_key(id))
        .map(|id| Utf8PathBuf::from("skills").join(id))
        .collect::<Vec<_>>();
    if let Some(mine) = linked::blob(repo, ours, PATH)?
        && linked::blob(repo, theirs, PATH)?.is_some_and(|other| other != mine)
    {
        paths.push(Utf8PathBuf::from(PATH));
    }
    Ok(paths)
}

/// The skills one side left since `common`, by removing them or by making them
/// GitHub skills, and the other changed. Git merges file by file, so a file the
/// other side added would stay in the folder with no conflict to show for it.
/// Only deleting files is no change: a removal that was cut short leaves that.
/// A `.env` that changed is one only for a skill this machine removed: merging
/// the removal would take the new one from every machine.
pub(super) fn left_and_changed(
    repo: &Utf8Path,
    common: &str,
    ours: &str,
    theirs: &str,
) -> Result<Vec<Utf8PathBuf>, Failure> {
    let our_skills = skills_at(repo, Some(ours))?;
    let their_skills = skills_at(repo, Some(theirs))?;
    let our_changes = brought(repo, common, ours)?;
    let their_changes = brought(repo, common, theirs)?;
    let mut different = brought(repo, ours, theirs)?;
    different.extend(brought(repo, theirs, ours)?);
    let their_env = linked::brought(repo, common, theirs)?
        .iter()
        .filter(|path| is_env(path))
        .filter_map(|path| skill_of(path).map(str::to_owned))
        .collect::<BTreeSet<_>>();
    let left = |commit: &str, skills: &Skills, id: &str| {
        !skills.contains_key(id) || is_pointer(repo, commit, id) && !is_pointer(repo, common, id)
    };
    Ok(skills_at(repo, Some(common))?
        .into_keys()
        .filter(|id| {
            different.contains(id)
                && (their_changes.contains(id) && left(ours, &our_skills, id)
                    || our_changes.contains(id) && left(theirs, &their_skills, id)
                    || !our_skills.contains_key(id) && their_env.contains(id))
        })
        .map(|id| Utf8PathBuf::from("skills").join(id))
        .collect())
}

/// Whether the skill is one from GitHub in `commit`. What cannot be read as one
/// is not.
fn is_pointer(repo: &Utf8Path, commit: &str, id: &str) -> bool {
    git::System
        .blob_text(repo, &format!("{commit}:skills/{id}/SKILL.md"))
        .ok()
        .and_then(|text| parse_frontmatter(&text).ok().flatten())
        .is_some_and(|header| header.source.is_some())
}

/// Every file that moving from `head` to `next` writes or deletes.
pub(super) fn changed_files(
    repo: &Utf8Path,
    head: Option<&str>,
    next: &str,
) -> Result<Vec<Utf8PathBuf>, Failure> {
    let Some(head) = head else {
        return Ok(linked::files(repo, next)?);
    };
    let mut files = linked::brought(repo, head, next)?;
    files.extend(linked::brought(repo, next, head)?);
    Ok(files)
}

/// The files `commit` has in the skills of `paths`, but for a `.env`, and the
/// instructions when they are among `paths`.
pub(super) fn files_of(
    repo: &Utf8Path,
    commit: &str,
    paths: &[Utf8PathBuf],
) -> Result<Vec<Utf8PathBuf>, Failure> {
    let ids = paths
        .iter()
        .filter_map(|path| skill_of(path))
        .collect::<BTreeSet<_>>();
    Ok(linked::files(repo, commit)?
        .into_iter()
        .filter(|file| {
            !is_env(file) && skill_of(file).is_some_and(|id| ids.contains(id))
                || file == PATH && paths.contains(file)
        })
        .collect())
}

/// Whether `a` and `b`, cut to as many parts, are one entry of `root`: one is
/// the other, or a folder of it, on a disk that takes their spellings for one.
pub(super) fn meet_on_disk(root: &Utf8Path, a: &Utf8Path, b: &Utf8Path) -> bool {
    let parts = a.components().count().min(b.components().count());
    let cut = |path: &Utf8Path| root.join(path.components().take(parts).collect::<Utf8PathBuf>());
    // A file where a folder of the path would be: nothing is there.
    matches!(fs::is_same_entry(&cut(a), &cut(b)), Ok(true))
}

/// Whether `a` and `b` may be two spellings of one name, or of a folder of it.
/// Only the disk can tell for accents, so any name beyond ASCII may.
fn may_meet(a: &Utf8Path, b: &Utf8Path) -> bool {
    if !a.as_str().is_ascii() || !b.as_str().is_ascii() {
        return true;
    }
    let lower = |path: &Utf8Path| Utf8PathBuf::from(path.as_str().to_ascii_lowercase());
    let (a, b) = (lower(a), lower(b));
    a.starts_with(&b) || b.starts_with(&a)
}

/// Refuse when a file that was never sent is where a change writes or deletes
/// `files`: one of them, inside one, or a folder of one, however the disk lets
/// its name be spelled.
pub(super) fn unsent_in_the_way(repo: &Utf8Path, files: &[Utf8PathBuf]) -> Result<(), Failure> {
    let unsent = git::System
        .changed_paths(repo)?
        .into_iter()
        .filter(|path| {
            !matches!(
                fs::read_symlink(&repo.join(path)),
                Ok(fs::SymlinkTarget::Absent)
            )
        })
        .filter(|path| {
            files.iter().any(|file| {
                file.starts_with(path)
                    || path.starts_with(file)
                    || may_meet(file, path) && meet_on_disk(repo, file, path)
            })
        })
        .collect::<Vec<_>>();
    if unsent.is_empty() {
        return Ok(());
    }
    let unsent = unsent.iter().map(Utf8PathBuf::as_path).collect::<Vec<_>>();
    Err(conflict::unsent_file(&unsent, repo.as_str()))
}
