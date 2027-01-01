//! A sync that stops leaves on the branch none of the commits it made and did
//! not send: the next one would send them, with the text that was deleted
//! since. The files of this machine never change here.

use camino::{Utf8Path, Utf8PathBuf};

use crate::error::Failure;
use crate::git::linked;
use crate::git::{self, Git};
use crate::infra::fs;

use super::Global;
use super::commit::MESSAGE;
use super::receive::conflict_paths;

/// What a sync found when it started, for the process that does not finish it.
/// Each field ends with a NUL: see [`Journal::text`].
const JOURNAL: &str = ".git/ivar-sync-start";
/// The index as the sync found it.
const INDEX: &str = ".git/ivar-sync-index";

struct Journal {
    /// `HEAD` before the sync; none before the first commit.
    before: Option<String>,
    /// Where the sync last moved the branch.
    tip: Option<String>,
    /// Set once the branch is being taken back: from which commit, and to
    /// which, so that the index is still cleared if only the branch moved.
    undoing: Option<(String, Option<String>)>,
    /// What was staged before the sync.
    staged: Vec<Utf8PathBuf>,
}

impl Journal {
    fn text(&self) -> String {
        let (made, target) = match &self.undoing {
            Some((made, target)) => (Some(made), target.as_ref()),
            None => (None, None),
        };
        [self.before.as_ref(), self.tip.as_ref(), made, target]
            .into_iter()
            .map(|commit| commit.map_or("", String::as_str))
            .chain(self.staged.iter().map(|path| path.as_str()))
            .map(|field| format!("{field}\0"))
            .collect()
    }

    fn parse(text: &str) -> Option<Self> {
        let mut fields = text.strip_suffix('\0')?.split('\0');
        let mut commit = || {
            let field = fields.next()?;
            if field.is_empty() {
                return Some(None);
            }
            (matches!(field.len(), 40 | 64) && field.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| Some(field.to_owned()))
        };
        let (before, tip, made, target) = (commit()?, commit()?, commit()?, commit()?);
        Some(Self {
            before,
            tip,
            undoing: made.map(|made| (made, target)),
            staged: fields.map(Utf8PathBuf::from).collect(),
        })
    }

    /// `None` without a file, or with one that is not a journal.
    fn read(repo: &Utf8Path) -> Result<Option<Self>, Failure> {
        let Some(bytes) = fs::read_bytes(&repo.join(JOURNAL))? else {
            return Ok(None);
        };
        Ok(std::str::from_utf8(&bytes).ok().and_then(Self::parse))
    }

    fn write(&self, repo: &Utf8Path) -> Result<(), Failure> {
        // Whole or not at all, for a process that stops halfway.
        fs::write_atomic(&repo.join(JOURNAL), self.text().as_bytes())?;
        Ok(())
    }

    /// Whether the sync is what put the branch at `head`: where it last noted
    /// it, or further by moves it signed in the reflog, for a process that
    /// stopped before noting one. A commit somebody made on top is neither, and
    /// taking ours from under it would rewrite theirs.
    fn made(&self, repo: &Utf8Path, head: Option<&str>) -> Result<bool, Failure> {
        if head == self.tip.as_deref() {
            return Ok(true);
        }
        let Some(head) = head else {
            return Ok(false);
        };
        let moves = linked::head_moves(repo)?;
        if moves.first().is_none_or(|(commit, _)| commit != head) {
            return Ok(false);
        }
        for (commit, by_sync) in &moves {
            if Some(commit) == self.tip.as_ref() {
                return Ok(true);
            }
            if !by_sync {
                return Ok(false);
            }
            // Before the first commit the sync makes one move at most.
            if self.tip.is_none() {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// A repository in the middle of something of the person's is not touched.
fn busy(repo: &Utf8Path) -> Result<bool, Failure> {
    Ok(git::System.repo_state(repo)?.skip_reason().is_some())
}

fn forget(repo: &Utf8Path) -> Result<(), Failure> {
    // The journal first: without it the snapshot says nothing.
    for file in [JOURNAL, INDEX] {
        if fs::exists(&repo.join(file))? {
            fs::remove_file(&repo.join(file))?;
        }
    }
    Ok(())
}

/// Note where the sync starts from.
pub(super) fn start(repo: &Utf8Path) -> Result<(), Failure> {
    if busy(repo)? {
        return Ok(());
    }
    if let Some(index) = fs::read_bytes(&repo.join(".git/index"))? {
        fs::write_atomic(&repo.join(INDEX), &index)?;
    }
    let head = linked::commit(repo, "HEAD")?;
    let mut staged = linked::staged(repo)?.into_iter().collect::<Vec<_>>();
    staged.sort();
    Journal {
        before: head.clone(),
        tip: head,
        undoing: None,
        staged,
    }
    .write(repo)
}

/// Note where a step of the sync left the branch.
pub(super) fn advance(repo: &Utf8Path) -> Result<(), Failure> {
    let Some(mut journal) = Journal::read(repo)? else {
        return Ok(());
    };
    let head = linked::commit(repo, "HEAD")?;
    if journal.tip != head && journal.made(repo, head.as_deref())? {
        journal.tip = head;
        journal.write(repo)?;
    }
    Ok(())
}

/// The sync ended well: what it committed stays.
pub(super) fn finish(repo: &Utf8Path) -> Result<(), Failure> {
    forget(repo)
}

/// Undo what a sync that never ended left, if there was one.
pub(super) fn recover(global: &Global) -> Result<(), Failure> {
    let repo = global.layout.repo();
    if !fs::exists(&repo.join(JOURNAL))? {
        return Ok(());
    }
    match Journal::read(&repo)? {
        Some(journal) => roll_back(global, journal, true),
        None => forget(&repo),
    }
}

/// Undo what this sync, which is stopping, did to the branch and the index.
pub(super) fn stop(global: &Global) -> Result<(), Failure> {
    match Journal::read(&global.layout.repo())? {
        Some(journal) => roll_back(global, journal, false),
        None => Ok(()),
    }
}

fn roll_back(global: &Global, mut journal: Journal, interrupted: bool) -> Result<(), Failure> {
    let repo = global.layout.repo();
    if busy(&repo)? {
        return Ok(());
    }
    let head = linked::commit(&repo, "HEAD")?;
    let (made, target) = if let Some((made, target)) = journal.undoing.clone() {
        if head == target {
            clear_index(&repo, &journal, &made, target.as_deref())?;
            return forget(&repo);
        }
        if head.as_ref() != Some(&made) {
            return forget(&repo);
        }
        (made, target)
    } else {
        if let Some(before) = journal.before.as_deref()
            && !holds(&repo, head.as_deref(), before)?
        {
            return forget(&repo);
        }
        if !journal.made(&repo, head.as_deref())? {
            return forget(&repo);
        }
        let target = target(global, &repo, head.as_deref(), journal.before.as_deref())?;
        let Some(made) = head.clone().filter(|_| head != target) else {
            // A step may still have unstaged something before it stopped.
            if !interrupted {
                restage(&repo, &journal)?;
            }
            return forget(&repo);
        };
        linked::keep_unsent(&repo, &made)?;
        journal.undoing = Some((made.clone(), target.clone()));
        journal.write(&repo)?;
        (made, target)
    };
    linked::move_head(&repo, target.as_deref(), Some(&made))?;
    clear_index(&repo, &journal, &made, target.as_deref())?;
    forget(&repo)
}

/// Whether the history of `head` has `commit`, which may be gone by now.
fn holds(repo: &Utf8Path, head: Option<&str>, commit: &str) -> Result<bool, Failure> {
    let Some(head) = head else {
        return Ok(false);
    };
    if linked::commit(repo, commit)?.is_none() {
        return Ok(false);
    }
    Ok(linked::common_ancestor(repo, commit, head)?.as_deref() == Some(commit))
}

/// Where the branch goes back to: what it had `before`, and the last commit of
/// the repository that reached this disk. Going back past that one would make
/// the next sync record what arrived as ours, or as removed.
fn target(
    global: &Global,
    repo: &Utf8Path,
    head: Option<&str>,
    before: Option<&str>,
) -> Result<Option<String>, Failure> {
    let arrived = match (head, linked::commit(repo, linked::REMOTE_HEAD)?) {
        (Some(head), Some(theirs)) => linked::common_ancestor(repo, head, &theirs)?,
        _ => None,
    };
    let (before, arrived) = match (before, arrived) {
        (Some(before), Some(arrived)) => (before, arrived),
        (before, arrived) => return Ok(before.map(str::to_owned).or(arrived)),
    };
    let common = linked::common_ancestor(repo, before, &arrived)?;
    if common.as_deref() == Some(arrived.as_str()) {
        Ok(Some(before.to_owned()))
    } else if common.as_deref() == Some(before) {
        Ok(Some(arrived))
    } else {
        join(global, repo, before, &arrived).map(Some)
    }
}

/// A commit of `before` and `arrived` alone, for when each has what the other
/// lacks. A conflict takes the side of `arrived`: this disk already has the
/// right result, which the next sync commits on top, and no text of the
/// commits being undone gets in.
fn join(global: &Global, repo: &Utf8Path, before: &str, arrived: &str) -> Result<String, Failure> {
    let stage = fs::TempDir::new_in(&global.layout.staging())?;
    let worktree = stage.path().join("repo");
    let git_dir = repo.join(".git");
    let system = git::System;
    system.prune_worktrees(&git_dir)?;
    let joined = system
        .add_detached_worktree(&git_dir, &worktree, before)
        .map_err(Failure::from)
        .and_then(|()| merge_keeping(repo, &worktree, before, arrived));
    // Whatever happened, git must not go on listing this folder.
    let _ = fs::remove_path(stage.path());
    let _ = system.prune_worktrees(&git_dir);
    joined
}

fn merge_keeping(
    repo: &Utf8Path,
    worktree: &Utf8Path,
    before: &str,
    arrived: &str,
) -> Result<String, Failure> {
    let system = git::System;
    if let Err(error) = linked::merge(worktree, arrived, MESSAGE) {
        let conflicts = system.conflicts(worktree)?;
        if conflicts.is_empty() {
            return Err(Failure::from(error));
        }
        let paths = conflict_paths(repo, &conflicts, Some(before), arrived)?;
        let files = linked::files(repo, arrived)?;
        let taken = files
            .iter()
            .filter(|file| paths.iter().any(|path| file.starts_with(path)))
            .map(Utf8PathBuf::as_path)
            .collect::<Vec<_>>();
        // Also the names git made up for one side of a file against a folder.
        let removed = conflicts
            .into_iter()
            .map(|conflict| conflict.path)
            .chain(paths.iter().cloned())
            .collect::<Vec<_>>();
        linked::settle_with(worktree, arrived, &removed, &taken, MESSAGE)?;
    }
    Ok(system.head_commit(worktree)?)
}

/// The index goes back too: an entry left in it for what is only in the undone
/// commits would keep it in the next one as it was, even once it is ignored.
fn clear_index(
    repo: &Utf8Path,
    journal: &Journal,
    made: &str,
    target: Option<&str>,
) -> Result<(), Failure> {
    let ours = |path: &&Utf8PathBuf| !journal.staged.contains(path);
    if let Some(target) = target {
        let added = linked::added_to_index(repo)?;
        let brought = linked::brought(repo, target, made)?;
        // What the undone commits removed left the index with them.
        let indexed = linked::indexed(repo)?;
        let restored = linked::brought(repo, made, target)?;
        let paths = brought
            .iter()
            .filter(|path| added.contains(*path))
            .chain(restored.iter().filter(|path| !indexed.contains(*path)))
            .filter(ours)
            .map(Utf8PathBuf::as_path)
            .collect::<Vec<_>>();
        linked::unstage(repo, &paths)?;
    } else {
        let files = linked::files(repo, made)?;
        let paths = files
            .iter()
            .filter(ours)
            .map(Utf8PathBuf::as_path)
            .collect::<Vec<_>>();
        linked::unindex(repo, &paths)?;
    }
    restage(repo, journal)
}

/// Stage again what was staged before the sync, as it was.
fn restage(repo: &Utf8Path, journal: &Journal) -> Result<(), Failure> {
    let snapshot = repo.join(INDEX);
    if !fs::exists(&snapshot)? {
        return Ok(());
    }
    let paths = journal
        .staged
        .iter()
        .map(Utf8PathBuf::as_path)
        .collect::<Vec<_>>();
    Ok(linked::restage(repo, &snapshot, &paths)?)
}

/// A push that reached the repository though its answer was lost left there a
/// commit this machine took off the branch. Joined to `HEAD`, it is not taken
/// for a change of another machine: what is on this disk went on from it. The
/// content stays that of `HEAD`, which is nothing when everything was deleted
/// since.
pub(super) fn join_arrived(repo: &Utf8Path) -> Result<(), Failure> {
    let Some(theirs) = linked::commit(repo, linked::REMOTE_HEAD)? else {
        return Ok(());
    };
    let head = linked::commit(repo, "HEAD")?;
    for sent in linked::unsent(repo)? {
        if !holds(repo, Some(&theirs), &sent)? || holds(repo, head.as_deref(), &sent)? {
            continue;
        }
        let parents = head
            .as_deref()
            .into_iter()
            .chain([sent.as_str()])
            .collect::<Vec<_>>();
        let joined = linked::commit_tree(repo, head.as_deref(), &parents, MESSAGE)?;
        linked::move_head(repo, Some(&joined), head.as_deref())?;
        break;
    }
    Ok(())
}
