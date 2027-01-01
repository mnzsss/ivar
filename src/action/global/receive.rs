//! Move the copy of this machine to what the repository has, without losing or
//! sending what only this machine has.

use std::collections::{HashMap, HashSet};

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::global::same_names;
use crate::error::{Failure, FixAction};
use crate::git::linked;
use crate::git::{self, Git};
use crate::infra::{fs, hash};

use super::commit::tracked_at_head;
use super::instructions::shared_at;
use super::sync::{ATTEMPTS, Skills};
use super::{Global, clash, conflict};

pub(super) fn receive(
    global: &mut Global,
    repo: &Utf8Path,
    head: Option<&str>,
    theirs: Option<&str>,
    attempt: usize,
) -> Result<Option<(Skills, Skills)>, Failure> {
    let unmoved = (Skills::new(), Skills::new());
    let Some(theirs) = theirs else {
        return Ok(Some(unmoved));
    };
    let theirs_files = linked::files(repo, theirs)?;
    if conflict::skills_path(&theirs_files) {
        return Err(conflict::not_a_folder());
    }
    // Set only when each side has a commit the other lacks. A merge of
    // anything else would be a new commit on every sync.
    let mut diverged = None;
    // Skills of one name that differ, between machines that never synced.
    let mut different = Vec::new();
    // Skills git would merge into a half: see `clash::left_and_changed`.
    let mut halved = Vec::new();
    // See `clash::env_to_keep`.
    let mut env = Vec::new();
    if let Some(head) = head {
        let common = linked::common_ancestor(repo, head, theirs)?;
        if common.as_deref() == Some(theirs) {
            return Ok(Some(unmoved));
        }
        if common.is_none() {
            different = clash::never_synced(repo, head, theirs)?;
        }
        if common.as_deref() != Some(head) {
            diverged = Some(head);
            if let Some(common) = common.as_deref() {
                halved = clash::left_and_changed(repo, common, head, theirs)?;
                env = clash::env_to_keep(repo, common, head, theirs)?;
            }
        }
    }
    clash::repository_in_the_way(global, repo, theirs)?;
    let old = shared_at(repo, head)?;
    let stage = fs::TempDir::new_in(&global.layout.staging())?;
    let git_dir = repo.join(".git");
    let system = git::System;
    system.prune_worktrees(&git_dir)?;
    let entered = match diverged {
        Some(head) if !different.is_empty() => {
            Err(refuse(global, repo, stage.path(), head, theirs, &different))
        }
        _ => assemble(global, repo, stage.path(), diverged, theirs, halved, &env),
    }
    .map(|next| (fast_forward(repo, head, &next), next));
    // Whatever happened, git must not go on listing this folder.
    let _ = fs::remove_path(stage.path());
    let _ = system.prune_worktrees(&git_dir);
    let (forwarded, next) = entered?;
    if let Err(error) = forwarded? {
        if attempt + 1 == ATTEMPTS {
            clash::unsent_in_the_way(repo, &clash::changed_files(repo, head, &next)?)?;
            return Err(Failure::from(error));
        }
        return Ok(None);
    }
    let new = shared_at(repo, Some(&next))?;
    Ok(Some((old, new)))
}

/// The paths, each ended by a NUL, that [`fast_forward`] took away and may
/// still owe. It is in `.git`, where it outlives the process and no commit
/// takes it.
const TAKEN: &str = ".git/ivar-taken";

/// Move `repo` forward to `next`. Each file of [`only_respelled`] is taken away
/// first, and [`put_back`] if git does not move. The inner result is what git
/// answered; the outer one fails when a file could not be taken or put back.
fn fast_forward(
    repo: &Utf8Path,
    head: Option<&str>,
    next: &str,
) -> Result<Result<(), git::Error>, Failure> {
    let respelled = match head {
        Some(head) => only_respelled(repo, head, next)?,
        None => Vec::new(),
    };
    if !respelled.is_empty() {
        let list = respelled
            .iter()
            .map(|path| format!("{path}\0"))
            .collect::<String>();
        // Before the first file goes, for a process that stops halfway.
        fs::write_atomic(&repo.join(TAKEN), list.as_bytes())?;
    }
    let forwarded = respelled
        .iter()
        .try_for_each(|path| fs::remove_file(&repo.join(path)))
        .map_err(Failure::from)
        .map(|()| git::System.fast_forward_to(repo, next));
    put_back(repo)?;
    forwarded
}

/// Restore from `HEAD` each file of [`TAKEN`] that `HEAD` still has and nothing
/// stands in place of. Every one is tried, and the list stays until none is
/// missing, so that no commit records such a file as removed.
pub(super) fn put_back(repo: &Utf8Path) -> Result<(), Failure> {
    let list = repo.join(TAKEN);
    let Some(taken) = fs::read_text(&list)? else {
        return Ok(());
    };
    let tracked = tracked_at_head(repo)?.into_iter().collect::<HashSet<_>>();
    let mut missing = Vec::new();
    let mut detail = String::new();
    for path in taken.split_terminator('\0').map(Utf8Path::new) {
        if !tracked.contains(path) {
            continue;
        }
        let restored = match fs::read_symlink(&repo.join(path)) {
            Ok(fs::SymlinkTarget::Absent) => {
                linked::restore(repo, path).map_err(|error| error.to_string())
            }
            Ok(_) => Ok(()),
            Err(error) => Err(error.to_string()),
        };
        if let Err(error) = restored {
            missing.push(format!("`{path}`"));
            detail = error;
        }
    }
    if missing.is_empty() {
        fs::remove_file(&list)?;
        return Ok(());
    }
    Err(Failure::failed(
        "skill.global.not_restored",
        format!(
            "could not restore in `{repo}`: {}",
            missing.join(", ")
        ),
    )
    .expected("the files as the last commit has them")
    .actual(detail)
    .fix(
        FixAction::safe(
            "skill.global.restore_again",
            "Their content is in the last commit. Correct what stopped git, then sync again, which restores them first.",
        )
        .command("ivar skill sync -g"),
    ))
}

/// The files of `head`, clean in `repo`, that `next` has under a name that
/// differs only in case or accents, on a disk that takes both for one entry.
/// Git would not write the new name over such a file, which to it is not in the
/// index.
fn only_respelled(repo: &Utf8Path, head: &str, next: &str) -> Result<Vec<Utf8PathBuf>, Failure> {
    let old = linked::files(repo, head)?;
    let new = linked::files(repo, next)?;
    let had = old.iter().collect::<HashSet<_>>();
    let has = new.iter().collect::<HashSet<_>>();
    let mut arriving = HashMap::<_, Vec<_>>::new();
    for file in new.iter().filter(|file| !had.contains(file)) {
        arriving
            .entry(git::folded(file.as_str()))
            .or_default()
            .push(file);
    }
    let mut respelled = old
        .iter()
        .filter(|file| !has.contains(file))
        .filter(|file| {
            arriving
                .get(&git::folded(file.as_str()))
                .is_some_and(|names| {
                    // What cannot be inspected is not there to be in the way.
                    names.iter().any(|name| {
                        matches!(
                            fs::is_same_entry(&repo.join(file), &repo.join(name)),
                            Ok(true)
                        )
                    })
                })
        })
        .cloned()
        .collect::<Vec<_>>();
    if !respelled.is_empty() {
        // A file changed here stays, for the refusal to name.
        let changed = git::System.changed_paths(repo)?;
        respelled.retain(|file| !changed.contains(file));
    }
    Ok(respelled)
}

/// Put together, in a worktree of its own, the commit this machine moves to:
/// `theirs`, merged into `ours` when there is something of ours to keep.
fn assemble(
    global: &Global,
    repo: &Utf8Path,
    stage: &Utf8Path,
    ours: Option<&str>,
    theirs: &str,
    halved: Vec<Utf8PathBuf>,
    env: &[Utf8PathBuf],
) -> Result<String, Failure> {
    let system = git::System;
    let worktree = &stage.join("repo");
    system.add_detached_worktree(&repo.join(".git"), worktree, ours.unwrap_or(theirs))?;
    if let Some(ours) = ours {
        let mut paths = halved;
        let message = "chore(skills): Sync global skills";
        linked::take(worktree, theirs, env, message)?;
        if let Err(error) = linked::merge(worktree, theirs, message) {
            let conflicts = system.conflicts(worktree)?;
            if conflicts.is_empty() {
                return Err(Failure::from(error));
            }
            let found = conflict_paths(repo, &conflicts, Some(ours), theirs)?;
            paths.extend(without_waiting_env(repo, found, ours, &paths)?);
        }
        if !paths.is_empty() {
            return Err(refuse(global, repo, stage, ours, theirs, &paths));
        }
    }
    let next = system.head_commit(worktree)?;
    let files = linked::files(repo, &next)?;
    let mut pairs = same_names(&files);
    // The disk decides: where `.GIT` finds `.git`, two such names are one.
    if !pairs.is_empty() && !fs::exists(&repo.join(".GIT"))? {
        pairs.clear();
    }
    if pairs.is_empty() {
        pairs = same_accents(worktree, &files);
    }
    if !pairs.is_empty() {
        return Err(conflict::same_name(&pairs, repo.as_str()));
    }
    keep_ignored(repo, worktree, &next)?;
    Ok(next)
}

/// `found` without each `.env` this machine only removed, of a skill that
/// already waits as a whole in `halved`: the commands for the skill settle it,
/// and naming it would ask for a merge by hand.
fn without_waiting_env(
    repo: &Utf8Path,
    found: Vec<Utf8PathBuf>,
    ours: &str,
    halved: &[Utf8PathBuf],
) -> Result<Vec<Utf8PathBuf>, Failure> {
    let ours = linked::files(repo, ours)?;
    Ok(found
        .into_iter()
        .filter(|path| {
            !clash::is_env(path)
                || ours.contains(path)
                || !halved.iter().any(|folder| path.starts_with(folder))
        })
        .collect())
}

/// The files that differ only in how an accent is written, on a disk that takes
/// the two ways for one. It is asked in `worktree`, where they were just
/// written: two that are one entry there are such a pair.
fn same_accents(worktree: &Utf8Path, files: &[Utf8PathBuf]) -> Vec<(Utf8PathBuf, Utf8PathBuf)> {
    let mut seen = HashMap::new();
    let mut pairs = Vec::new();
    for file in files.iter().filter(|file| !file.as_str().is_ascii()) {
        // What cannot be inspected is not there to be confused with another.
        if let Ok(Some(entry)) = fs::entry_id(&worktree.join(file))
            && let Some(first) = seen.insert(entry, file)
        {
            pairs.push((first.clone(), file.clone()));
        }
    }
    pairs
}

/// The refusal of a conflict over `paths`. What is in the way of `theirs` comes
/// first: the commands of the conflict put that version in place, its rules
/// included, over whatever stands where one of its folders or files goes.
fn refuse(
    global: &Global,
    repo: &Utf8Path,
    stage: &Utf8Path,
    ours: &str,
    theirs: &str,
    paths: &[Utf8PathBuf],
) -> Failure {
    let worktree = stage.join("theirs");
    let checked = git::System
        .add_detached_worktree(&repo.join(".git"), &worktree, theirs)
        .map_err(Failure::from)
        .and_then(|()| keep_ignored(repo, &worktree, theirs))
        .and_then(|()| clash::unsent_in_the_way(repo, &clash::files_of(repo, theirs, paths)?))
        .and_then(|()| clash::env_of(repo, ours, theirs, paths));
    match checked {
        Ok(env) => global.conflict(ours, paths, &env),
        Err(failure) => failure,
    }
}

/// Before `commit`, checked out in `worktree`, takes the place of the copy in
/// `repo`: refuse if it would replace what git ignores there, or bring it back
/// with a `!` rule, and go on ignoring what its rules no longer name.
fn keep_ignored(repo: &Utf8Path, worktree: &Utf8Path, commit: &str) -> Result<(), Failure> {
    let ignored = linked::ignored(repo)?;
    if ignored.is_empty() {
        return Ok(());
    }
    let files = linked::files(repo, commit)?;
    let in_the_way = in_the_way(repo, worktree, &files, &ignored);
    if !in_the_way.is_empty() {
        let paths = in_the_way
            .iter()
            .map(Utf8PathBuf::as_path)
            .collect::<Vec<_>>();
        return Err(conflict::ignored_file(&paths, repo.as_str()));
    }
    // After the look above, which compares what the commit itself has.
    bring_local_rules(repo, worktree)?;
    make_folders(worktree, &ignored)?;
    let rules = linked::check_rules(worktree, &ignored)?;
    // A file the commit brings, with the content it has here, is the skill's.
    let brought = files
        .iter()
        .map(|file| file.as_str())
        .collect::<HashSet<_>>();
    let ours = ignored
        .iter()
        .map(String::as_str)
        .filter(|path| !brought.contains(path));
    let reincluded = ours
        .clone()
        .filter(|path| {
            rules.reincluded.contains(*path) && !hash::left_by_programs(Utf8Path::new(path))
        })
        .map(Utf8Path::new)
        .collect::<Vec<_>>();
    if !reincluded.is_empty() {
        return Err(conflict::reincluded_file(&reincluded, repo.as_str()));
    }
    linked::go_on_ignoring(repo, ours.filter(|path| !rules.ignored.contains(*path)))?;
    Ok(())
}

/// Copy to `worktree` the `.gitignore` files that stay in `repo` because no
/// commit carries them, so that its rules are those this machine will have.
fn bring_local_rules(repo: &Utf8Path, worktree: &Utf8Path) -> Result<(), Failure> {
    for path in linked::untracked_rules(repo)? {
        let mine = repo.join(&path);
        // Git reads no rules through a link. And what the commit has stays, a
        // link too: writing through one could reach any folder.
        if !is_plain_file(&mine) || !has_room(worktree, &path) {
            continue;
        }
        if let Some(rules) = fs::read_bytes(&mine)? {
            let copy = worktree.join(&path);
            if let Some(parent) = copy.parent() {
                fs::ensure_dir(parent)?;
            }
            fs::write_bytes(&copy, &rules)?;
        }
    }
    Ok(())
}

/// Make in `worktree` the folders git ignores as a whole, so that its rules for
/// folders match them.
fn make_folders(worktree: &Utf8Path, ignored: &[String]) -> Result<(), Failure> {
    for folder in ignored.iter().filter_map(|path| path.strip_suffix('/')) {
        if has_room(worktree, Utf8Path::new(folder)) {
            fs::ensure_dir(&worktree.join(folder))?;
        }
    }
    Ok(())
}

/// Whether `path` can be made under `root`: nothing is there, and only real
/// folders, or nothing, lead to it.
fn has_room(root: &Utf8Path, path: &Utf8Path) -> bool {
    let absent = |path: &Utf8Path| {
        matches!(
            fs::read_symlink(&root.join(path)),
            Ok(fs::SymlinkTarget::Absent)
        )
    };
    absent(path)
        && path
            .ancestors()
            .skip(1)
            .filter(|parent| !parent.as_str().is_empty())
            .all(|parent| absent(parent) || fs::is_real_dir(&root.join(parent)).unwrap_or(false))
}

/// What a commit would replace of what git ignores in `repo`: its files, or the
/// link one of them would go through, each once.
fn in_the_way(
    repo: &Utf8Path,
    worktree: &Utf8Path,
    files: &[Utf8PathBuf],
    ignored: &[String],
) -> Vec<Utf8PathBuf> {
    let accented = ignored
        .iter()
        .map(|path| Utf8Path::new(path.trim_end_matches('/')))
        .filter(|path| !path.as_str().is_ascii())
        .collect::<Vec<_>>();
    // Without case, as a disk may be: the disk itself answers below.
    let ignored = ignored
        .iter()
        .map(|path| path.trim_end_matches('/').to_lowercase())
        .collect::<HashSet<_>>();
    let holding = ignored
        .iter()
        .flat_map(|path| path.match_indices('/').map(|(end, _)| path.split_at(end).0))
        .collect::<HashSet<_>>();
    let mut named = HashSet::new();
    files
        .iter()
        .filter_map(|file| {
            let name = file.as_str().to_lowercase();
            let meets = holding.contains(name.as_str())
                || ignored.contains(&name)
                || name
                    .match_indices('/')
                    .any(|(end, _)| ignored.contains(name.split_at(end).0))
                || meets_accented(repo, file, &accented);
            if !meets {
                return None;
            }
            // Before what programs left: even such a file takes the link away.
            link_above(repo, file).or_else(|| {
                (!hash::left_by_programs(file)
                    && would_replace(&worktree.join(file), &repo.join(file)))
                .then_some(file.as_path())
            })
        })
        .filter(|path| named.insert(*path))
        .map(Utf8Path::to_owned)
        .collect()
}

/// The first link, from the top of `repo`, among the folders that lead to
/// `file`. A checkout puts a folder in its place, and `lstat` of `file` looks
/// through it. A folder that cannot be read is left to [`would_replace`], which
/// gets the same error.
fn link_above<'a>(repo: &Utf8Path, file: &'a Utf8Path) -> Option<&'a Utf8Path> {
    let folders = file
        .ancestors()
        .skip(1)
        .filter(|folder| !folder.as_str().is_empty())
        .collect::<Vec<_>>();
    folders.into_iter().rev().find(|folder| {
        matches!(
            fs::read_symlink(&repo.join(folder)),
            Ok(fs::SymlinkTarget::Target(_))
        )
    })
}

/// Whether `file` meets one of `ignored` on a disk that takes the two ways to
/// write an accent for one name: both cut to as many parts are one entry of
/// `repo`.
fn meets_accented(repo: &Utf8Path, file: &Utf8Path, ignored: &[&Utf8Path]) -> bool {
    if file.as_str().is_ascii() {
        return false;
    }
    ignored
        .iter()
        .any(|path| clash::meet_on_disk(repo, file, path))
}

/// Whether writing `incoming` at `mine` loses something. An error counts as
/// something there: it is the answer when a file stands where a folder of the
/// path would be.
fn would_replace(incoming: &Utf8Path, mine: &Utf8Path) -> bool {
    match fs::read_symlink(mine) {
        Ok(fs::SymlinkTarget::Absent) => false,
        Ok(fs::SymlinkTarget::NotASymlink) => !same_file(incoming, mine),
        _ => true,
    }
}

/// Whether both are plain files, not links, with the same bytes.
fn same_file(a: &Utf8Path, b: &Utf8Path) -> bool {
    let read = |path: &Utf8Path| {
        is_plain_file(path)
            .then(|| fs::read_bytes(path).ok().flatten())
            .flatten()
    };
    read(a).is_some_and(|bytes| read(b) == Some(bytes))
}

/// Whether `path` is a file, and not a link to one.
fn is_plain_file(path: &Utf8Path) -> bool {
    matches!(fs::read_symlink(path), Ok(fs::SymlinkTarget::NotASymlink))
        && matches!(fs::is_file(path), Ok(true))
}

/// Take away what is left of the skills `after` does not have: git keeps a
/// folder that holds something it does not track.
pub(super) fn clean_removed(global: &Global, before: &Skills, after: &Skills) {
    let repo = global.layout.repo();
    let Ok(entries) = fs::read_dir(&global.layout.skills()) else {
        return;
    };
    for entry in entries {
        let id = entry.file_name().unwrap_or_default();
        if id.starts_with('.')
            || after.contains_key(id)
            || !fs::is_real_dir(&entry).unwrap_or(false)
            || !matches!(hash::holds_nothing(&entry), Ok(true))
        {
            continue;
        }
        // A folder git never had, with no leftover: somebody just made it. An
        // empty folder under a once-removed name is taken for a leftover, even
        // one just made: a removal left unfinished looks the same.
        // Git is asked last, and when it cannot answer the folder stays.
        if before.contains_key(id)
            || has_leftover(&entry)
            || matches!(
                linked::ever_tracked(&repo, "HEAD", &format!("skills/{id}")),
                Ok(true)
            )
        {
            clean_folder(&entry);
        }
    }
}

fn is_leftover(path: &Utf8Path) -> bool {
    path.file_name()
        .is_some_and(|name| hash::LEFT_BY_PROGRAMS.contains(&name))
}

fn has_leftover(dir: &Utf8Path) -> bool {
    fs::read_dir(dir).is_ok_and(|entries| {
        entries.iter().any(|entry| {
            is_leftover(entry) || fs::is_real_dir(entry).unwrap_or(false) && has_leftover(entry)
        })
    })
}

/// Delete what programs left in `dir`, then the folders that are empty, from
/// the inside out. Anything else keeps its folder, and no link is followed.
pub(super) fn clean_folder(dir: &Utf8Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries {
        if is_leftover(&entry) {
            let _ = fs::remove_path(&entry);
        } else if fs::is_real_dir(&entry).unwrap_or(false) {
            clean_folder(&entry);
        }
    }
    let _ = fs::remove_empty_dir(dir);
}

fn conflict_paths(
    repo: &Utf8Path,
    conflicts: &[git::Conflict],
    head: Option<&str>,
    theirs: &str,
) -> Result<Vec<Utf8PathBuf>, Failure> {
    let theirs_files = linked::files(repo, theirs)?;
    let ours_files = head
        .map(|head| linked::files(repo, head))
        .transpose()?
        .unwrap_or_default();
    Ok(conflicts
        .iter()
        .map(|conflict| {
            let path = &conflict.path;
            if !theirs_files.contains(path) && !ours_files.contains(path) {
                path.parent()
                    .and_then(|parent| {
                        path.file_name().and_then(|name| {
                            name.rsplit_once('~').map(|(base, _)| parent.join(base))
                        })
                    })
                    .unwrap_or_else(|| path.clone())
            } else {
                path.clone()
            }
        })
        .collect())
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/receive.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/global/receive_own.rs"]
mod own_tests;
