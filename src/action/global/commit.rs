//! What a sync commits of the skills on this machine, and what it leaves out.

use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};

use crate::error::{Failure, FixAction, Warning};
use crate::git::linked;
use crate::git::{self, CommitOutcome, Git};
use crate::infra::fs;

use super::receive::put_back;
use super::sync::skill_of;
use super::{Global, conflict};

pub(super) fn require_commit(global: &Global) -> Result<(), Failure> {
    if let CommitOutcome::Skipped(reason) = commit_here(global)? {
        return Err(repository_busy(reason, &global.layout.repo()));
    }
    Ok(())
}
fn commit_here(global: &Global) -> Result<CommitOutcome, Failure> {
    let repo = global.layout.repo();
    // A sync that stopped halfway must not have its files taken for removed.
    put_back(&repo)?;
    let tracked = tracked_at_head(&repo)?;
    let kept = global.kept_here(&tracked)?;
    refuse_nested(&repo, &kept)?;
    // Also what only the index has: left there, it stops what arrives.
    let pending = git::System.changed_paths(&repo)?;
    // Before `skills/`: a repository there holds back only the skills.
    let known = || tracked.iter().chain(&pending);
    let mut paths = Vec::from_iter(global.instructions_to_commit(known()));
    let skills = global.layout.skills();
    if has_git(&skills)? {
        return Ok(git::System.commit_paths(&repo, &paths, "chore(skills): Sync global skills")?);
    }
    if fs::is_real_dir(&skills)? {
        for entry in fs::read_dir(&skills)? {
            let id = entry.file_name().unwrap_or_default();
            if !kept.contains_key(id) {
                paths.push(Utf8PathBuf::from("skills").join(id));
            }
        }
    }
    for path in known() {
        if let Some(name) = skill_of(path)
            && !kept.contains_key(name)
        {
            let relative = Utf8PathBuf::from("skills").join(name);
            if !paths.contains(&relative) {
                paths.push(relative);
            }
        }
    }
    let system = git::System;
    system
        .commit_paths(&repo, &paths, "chore(skills): Sync global skills")
        .map_err(Failure::from)
}

/// The files git follows as of `HEAD`; none before the first commit.
pub(super) fn tracked_at_head(repo: &Utf8Path) -> Result<Vec<Utf8PathBuf>, Failure> {
    Ok(linked::commit(repo, "HEAD")?
        .map(|commit| linked::files(repo, &commit))
        .transpose()?
        .unwrap_or_default())
}

/// The folders under `skills/` git would take for a repository rather than for
/// their files, as git itself lists them: one that is ignored, or whose files
/// it already follows, is not among them.
fn nested_repositories(repo: &Utf8Path) -> Result<Vec<Utf8PathBuf>, Failure> {
    Ok(git::System
        .changed_paths(repo)?
        .into_iter()
        .filter(|path| path.as_str().ends_with('/') && skill_of(path).is_some())
        .collect())
}

/// A repository inside a skill that is not left out as a whole: git already
/// follows the skill, so holding it back would strand its other changes.
fn refuse_nested(repo: &Utf8Path, kept: &BTreeMap<String, Utf8PathBuf>) -> Result<(), Failure> {
    // The whole of `skills/` stays here, so there is nothing to refuse.
    if kept.contains_key("skills") {
        return Ok(());
    }
    let folders = nested_repositories(repo)?
        .into_iter()
        .filter(|path| skill_of(path).is_some_and(|id| !kept.contains_key(id)))
        .map(|path| format!("`{}`", repo.join(path.as_str().trim_end_matches('/'))))
        .collect::<Vec<_>>()
        .join(", ");
    if folders.is_empty() {
        return Ok(());
    }
    Err(Failure::blocked(
        "skill.global.nested_repository",
        format!("git repositories inside skills that are already shared: {folders}"),
    )
    .expected("plain files inside a shared skill")
    .actual(conflict::UNTOUCHED)
    .fix(FixAction::unsafe_(
        "skill.global.remove_nested",
        "In each folder listed, delete `.git` to send its files, or move the folder out of the skill. Then sync again.",
    )))
}

fn repository_busy(reason: git::SkipReason, repo: &Utf8Path) -> Failure {
    Failure::blocked(
        "skill.global.repository_busy",
        format!("the global repository cannot take a commit: {reason}"),
    )
    .expected("a branch checked out, with no merge or rebase to finish")
    .fix(FixAction::unsafe_(
        "skill.global.finish_git",
        format!("Finish or undo it with git in `{repo}`, then sync again."),
    ))
}

/// Whether `dir` has a `.git` of any kind, also a link that leads nowhere.
pub(super) fn has_git(dir: &Utf8Path) -> Result<bool, Failure> {
    Ok(fs::read_symlink(&dir.join(".git"))? != fs::SymlinkTarget::Absent)
}

impl Global {
    /// What no commit takes, by skill id, with the folder that is the
    /// repository: skills that are or hold one, or `skills` alone when the
    /// whole folder is one. Git would keep a number in place of its files, or
    /// refuse the commit of all. A skill with files in `head` is one git
    /// already follows file by file, and a link goes into the commit as a
    /// link.
    pub(super) fn kept_here(
        &self,
        head: &[Utf8PathBuf],
    ) -> Result<BTreeMap<String, Utf8PathBuf>, Failure> {
        let skills = self.layout.skills();
        let mut kept = BTreeMap::new();
        if has_git(&skills)? {
            kept.insert("skills".to_owned(), skills);
            return Ok(kept);
        }
        let followed = |id: &str| {
            let relative = Utf8PathBuf::from("skills").join(id);
            head.iter().any(|file| file.starts_with(&relative))
        };
        if fs::is_real_dir(&skills)? {
            for entry in fs::read_dir(&skills)? {
                let id = entry.file_name().unwrap_or_default();
                if fs::is_real_dir(&entry).unwrap_or(false)
                    && has_git(&entry).unwrap_or(false)
                    && !followed(id)
                {
                    kept.insert(id.to_owned(), entry.clone());
                }
            }
        }
        let repo = self.layout.repo();
        for path in nested_repositories(&repo)? {
            if let Some(id) = skill_of(&path)
                && !followed(id)
            {
                kept.entry(id.to_owned())
                    .or_insert_with(|| repo.join(path.as_str().trim_end_matches('/')));
            }
        }
        Ok(kept)
    }

    /// Put in `found` what a sync would refuse before a commit, without
    /// writing anything. Only a repository with a linked address has a sync.
    pub(super) fn sync_obstacles(&self, found: &mut Vec<Failure>) -> Result<(), Failure> {
        let repo = self.layout.repo();
        if !linked::is_repository(&repo)? || linked::origin(&repo)?.is_none() {
            return Ok(());
        }
        if let Some(reason) = git::System.repo_state(&repo)?.skip_reason() {
            found.push(repository_busy(reason, &repo));
        }
        match refuse_nested(&repo, &self.kept_here(&tracked_at_head(&repo)?)?) {
            Err(failure) if failure.code == "skill.global.nested_repository" => {
                found.push(failure);
                Ok(())
            }
            other => other,
        }
    }

    /// One warning for each thing [`Self::kept_here`] leaves out.
    pub(super) fn own_repositories(&self) -> Result<Vec<Warning>, Failure> {
        let repo = self.layout.repo();
        Ok(self
            .kept_here(&tracked_at_head(&repo)?)?
            .into_iter()
            .map(|(id, folder)| {
                let is = if folder == self.layout.skills() || folder == self.layout.skill(&id) {
                    "is a git repository of its own".to_owned()
                } else {
                    format!("holds a git repository in `{folder}`")
                };
                let what = format!(
                    "`{id}` {is}, so it stays on this machine. To send it, delete `{folder}/.git`"
                );
                Warning::new("skill.global.own_repository", id, what)
            })
            .collect())
    }
}
