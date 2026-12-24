//! What a sync commits of the skills on this machine, and what it leaves out.

use std::collections::BTreeSet;

use camino::{Utf8Path, Utf8PathBuf};

use crate::error::{Failure, FixAction, Warning};
use crate::git::linked;
use crate::git::{self, CommitOutcome, Git};
use crate::infra::fs;

use super::Global;
use super::sync::skill_of;

pub(super) fn require_commit(global: &Global) -> Result<(), Failure> {
    if let CommitOutcome::Skipped(reason) = commit_here(global)? {
        return Err(repository_busy(reason, &global.layout.repo()));
    }
    Ok(())
}
fn commit_here(global: &Global) -> Result<CommitOutcome, Failure> {
    let repo = global.layout.repo();
    let head = linked::commit(&repo, "HEAD")?;
    let tracked = head
        .as_deref()
        .map(|commit| linked::files(&repo, commit))
        .transpose()?
        .unwrap_or_default();
    let kept = global.kept_here(&tracked)?;
    let mut paths = Vec::new();
    let skills = global.layout.skills();
    if has_git(&skills)? {
        return Ok(git::System.commit_paths(&repo, &paths, "chore(skills): Sync global skills")?);
    }
    if fs::is_real_dir(&skills)? {
        for entry in fs::read_dir(&skills)? {
            let id = entry.file_name().unwrap_or_default();
            if !kept.contains(id) {
                paths.push(Utf8PathBuf::from("skills").join(id));
            }
        }
    }
    for path in tracked.iter().filter(|path| path.starts_with("skills/")) {
        if let Some(name) = skill_of(path) {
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
    /// What no commit takes: the ids of the skills that are repositories of
    /// their own, or `skills` alone when the whole folder is one. Git would
    /// keep a number in place of their files, or refuse the commit of all.
    /// A skill with files in `head` is one git already follows file by file,
    /// and a link goes into the commit as a link.
    pub(super) fn kept_here(&self, head: &[Utf8PathBuf]) -> Result<BTreeSet<String>, Failure> {
        let skills = self.layout.skills();
        let mut kept = BTreeSet::new();
        if has_git(&skills)? {
            kept.insert("skills".to_owned());
            return Ok(kept);
        }
        if fs::is_real_dir(&skills)? {
            for entry in fs::read_dir(&skills)? {
                let id = entry.file_name().unwrap_or_default();
                let relative = Utf8PathBuf::from("skills").join(id);
                if fs::is_real_dir(&entry).unwrap_or(false)
                    && has_git(&entry).unwrap_or(false)
                    && !head.iter().any(|file| file.starts_with(&relative))
                {
                    kept.insert(id.to_owned());
                }
            }
        }
        Ok(kept)
    }

    /// One warning for each thing [`Self::kept_here`] leaves out.
    pub(super) fn own_repositories(&self) -> Result<Vec<Warning>, Failure> {
        let repo = self.layout.repo();
        let head = linked::commit(&repo, "HEAD")?
            .map(|commit| linked::files(&repo, &commit))
            .transpose()?
            .unwrap_or_default();
        let whole = has_git(&self.layout.skills())?;
        Ok(self
            .kept_here(&head)?
            .into_iter()
            .map(|id| {
                let folder = if whole {
                    self.layout.skills()
                } else {
                    self.layout.skill(&id)
                };
                let what = format!(
                    "`{id}` is a git repository of its own, so it stays on this machine. To send it, delete `{folder}/.git`"
                );
                Warning::new("skill.global.own_repository", id, what)
            })
            .collect())
    }
}
