use std::collections::{BTreeMap, BTreeSet};
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::domain::global::GlobalSkill;
use crate::domain::provider::Provider;
use crate::error::{Failure, FixAction, Outcome, Report, Warning, WriteHuman};
use crate::git::linked;
use crate::git::{self, CommitOutcome, Git, PushOutcome};
use crate::infra::{fs, git_url::hide_credentials, hash};

use super::{Change, Global, conflict};

const ATTEMPTS: usize = 3;
pub(super) type Moved = BTreeMap<String, Change>;
type Skills = BTreeMap<String, String>;

#[derive(Debug, Serialize)]
pub struct GlobalSync {
    pub root: Utf8PathBuf,
    pub origin: Option<String>,
    pub received: Moved,
    pub sent: Moved,
    pub providers: BTreeSet<Provider>,
}

impl WriteHuman for GlobalSync {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let Some(origin) = self.origin.as_deref() else {
            return writeln!(
                w,
                "No repository is linked, so the global skills stay on this machine. To share them, link one: ivar init -g --origin <url>"
            );
        };
        if self.received.is_empty() && self.sent.is_empty() {
            return writeln!(w, "The global skills here and in {origin} are the same.");
        }
        if !self.received.is_empty() {
            writeln!(w, "Received from {origin}: {}", described(&self.received))?;
        }
        if !self.sent.is_empty() {
            writeln!(w, "Sent to {origin}: {}", described(&self.sent))?;
        }
        if !self.received.is_empty() {
            let ids = self
                .providers
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(
                w,
                "Agents: {ids}. One that is running may need a new conversation to notice."
            )?;
        }
        Ok(())
    }
}

pub fn sync(ctx: &super::Ctx) -> Outcome<GlobalSync> {
    let mut global = Global::write(ctx)?;
    let repo = global.layout.repo();
    let origin = linked::origin(&repo)?;
    let mut received = Moved::new();
    let mut sent = Moved::new();
    let mut warnings = Vec::new();
    if origin.is_some() {
        for attempt in 0..ATTEMPTS {
            let Some((got, gave, new_warnings)) = run_attempt(ctx, &mut global, attempt)? else {
                continue;
            };
            received.extend(got);
            sent.extend(gave);
            warnings = new_warnings;
            break;
        }
    } else {
        settle(ctx, &mut global, &mut warnings)?;
    }
    let report = GlobalSync {
        root: global.layout.root().to_path_buf(),
        origin: origin.as_deref().map(hide_credentials),
        received,
        sent,
        providers: global.config.providers.clone(),
    };
    Ok(Report::with_warnings(report, warnings))
}

fn run_attempt(
    ctx: &super::Ctx,
    global: &mut Global,
    attempt: usize,
) -> Result<Option<(Moved, Moved, Vec<Warning>)>, Failure> {
    let repo = global.layout.repo();
    require_commit(global)?;
    let initial = skills_at(&repo, linked::commit(&repo, "HEAD")?.as_deref())?;
    ctx.progress().step("fetching the global skills");
    let fetched = linked::fetch(&repo);
    ctx.progress().clear();
    fetched?;
    let head = linked::commit(&repo, "HEAD")?;
    let theirs = linked::commit(&repo, linked::REMOTE_HEAD)?;
    let Some(received) = receive(global, &repo, head.as_deref(), theirs.as_deref(), attempt)?
    else {
        return Ok(None);
    };
    clean_removed(global, &initial, &skills_at(&repo, head.as_deref())?);
    let mut warnings = Vec::new();
    settle(ctx, global, &mut warnings)?;
    require_commit(global)?;
    let mut sent = Moved::new();
    if linked::commit(&repo, "HEAD")? != theirs {
        ctx.progress().step("sending the global skills");
        let pushed = linked::push(&repo);
        ctx.progress().clear();
        match pushed? {
            PushOutcome::Pushed => sent.extend(moved(
                &skills_at(&repo, theirs.as_deref())?,
                &skills_at(&repo, linked::commit(&repo, "HEAD")?.as_deref())?,
            )),
            PushOutcome::NonFastForward(_) if attempt + 1 < ATTEMPTS => return Ok(None),
            PushOutcome::NonFastForward(detail) => return Err(sync_busy(detail)),
        }
    }
    Ok(Some((received, sent, warnings)))
}

fn receive(
    global: &mut Global,
    repo: &Utf8Path,
    head: Option<&str>,
    theirs: Option<&str>,
    attempt: usize,
) -> Result<Option<Moved>, Failure> {
    let mut received = Moved::new();
    let Some(theirs) = theirs else {
        return Ok(Some(received));
    };
    let theirs_files = linked::files(repo, theirs)?;
    if conflict::skills_path(&theirs_files) {
        return Err(conflict::not_a_folder(repo.as_str()));
    }
    if let Some(head) = head {
        let common = linked::common_ancestor(repo, head, theirs)?;
        if common.as_deref() == Some(theirs) {
            return Ok(Some(received));
        }
        if common.is_none() {
            let ours = skills_at(repo, Some(head))?;
            let remote = skills_at(repo, Some(theirs))?;
            let different = ours
                .iter()
                .filter(|(id, tree)| remote.get(*id).is_some_and(|other| other != *tree))
                .map(|(id, _)| Utf8PathBuf::from("skills").join(id))
                .collect::<Vec<_>>();
            if !different.is_empty() {
                return Err(global.conflict(head, &different));
            }
        }
    }
    if head == Some(theirs) {
        return Ok(Some(received));
    }
    let old = skills_at(repo, head)?;
    let stage = fs::TempDir::new_in(&global.layout.staging())?;
    let worktree = stage.path().join("repo");
    let git_dir = repo.join(".git");
    let system = git::System;
    system.prune_worktrees(&git_dir)?;
    system.add_detached_worktree(&git_dir, &worktree, head.unwrap_or(theirs))?;
    let merged = if head.is_some() {
        linked::merge(&worktree, theirs, "chore(skills): Sync global skills")
    } else {
        Ok(())
    };
    if let Err(error) = merged {
        let conflicts = system.conflicts(&worktree)?;
        if conflicts.is_empty() {
            return Err(Failure::from(error));
        }
        let paths = conflict_paths(repo, &conflicts, head, theirs)?;
        return Err(global.conflict(head.unwrap_or("HEAD"), &paths));
    }
    let next = system.head_commit(&worktree)?;
    let checked = linked::files(repo, &next)?;
    if let Some(pair) = crate::domain::global::same_names(&checked).first() {
        return Err(conflict::same_name(pair, repo.as_str()));
    }
    if let Err(error) = system.fast_forward_to(repo, &next) {
        if attempt + 1 == ATTEMPTS {
            return Err(Failure::from(error));
        }
        return Ok(None);
    }
    received.extend(moved(&old, &global.skills_at(Some(&next))?));
    let _ = fs::remove_path(stage.path());
    let _ = system.prune_worktrees(&git_dir);
    Ok(Some(received))
}

fn clean_removed(global: &Global, before: &Skills, after: &Skills) {
    let skills = global.layout.skills();
    let Ok(entries) = fs::read_dir(&skills) else {
        return;
    };
    for entry in entries {
        let id = entry.file_name().unwrap_or_default();
        if id.starts_with('.')
            || after.contains_key(id)
            || !fs::is_real_dir(&entry).unwrap_or(false)
        {
            continue;
        }
        if !matches!(hash::holds_nothing(&entry), Ok(true)) {
            continue;
        }
        let left = hash::LEFT_BY_PROGRAMS
            .iter()
            .any(|name| fs::exists(&entry.join(name)).unwrap_or(false));
        if !before.contains_key(id) && !left {
            continue;
        }
        for name in hash::LEFT_BY_PROGRAMS {
            let _ = fs::remove_path(&entry.join(name));
        }
        remove_empty_tree(&entry);
    }
}

fn remove_empty_tree(path: &Utf8Path) {
    let Ok(entries) = fs::read_dir(path) else {
        return;
    };
    for entry in entries {
        if fs::is_real_dir(&entry).unwrap_or(false) {
            remove_empty_tree(&entry);
        }
    }
    let _ = fs::remove_empty_dir(path);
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

fn sync_busy(detail: String) -> Failure {
    Failure::blocked(
        "skill.global.sync_busy",
        "another machine sent skills each time this one tried to",
    )
    .expected("the repository to stay still for a moment")
    .actual(detail)
    .fix(
        FixAction::safe("skill.global.sync_again", "Sync again in a moment.")
            .command("ivar skill sync -g"),
    )
}

fn require_commit(global: &Global) -> Result<(), Failure> {
    if let CommitOutcome::Skipped(reason) = commit_here(global)? {
        return Err(repository_busy(&format!("{reason:?}")));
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
    if fs::exists(&skills.join(".git"))? {
        return Ok(git::System.commit_paths(&repo, &paths, "chore(skills): Sync global skills")?);
    }
    if fs::is_real_dir(&skills)? {
        for entry in fs::read_dir(&skills)? {
            let id = entry.file_name().unwrap_or_default();
            let relative = Utf8PathBuf::from("skills").join(id);
            if kept.contains(id) {
                continue;
            }
            paths.push(relative);
        }
    }
    for path in tracked.iter().filter(|path| path.starts_with("skills/")) {
        let name = path
            .components()
            .nth(1)
            .map(|part| part.as_str().to_owned());
        if let Some(name) = name {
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

fn settle(
    ctx: &super::Ctx,
    global: &mut Global,
    warnings: &mut Vec<Warning>,
) -> Result<(), Failure> {
    let skills = global.skills()?;
    for (id, reason) in skills.unreadable {
        warnings.push(Warning::new("skill.unreadable", id, reason));
    }
    let mut github = super::downloads::GitHub::default();
    for skill in skills.skills {
        if let Some(source) = external(&skill) {
            let result = if source.sha.is_some() {
                global.download(
                    ctx,
                    &mut github.downloads,
                    skill.id.as_str(),
                    source,
                    source.sha.as_deref().unwrap_or(""),
                )
            } else {
                global
                    .follow(ctx, &mut github, skill.id.as_str(), source)
                    .and_then(|next| match next {
                        Some(next) => global.repin(skill.id.as_str(), &next),
                        None => Ok(()),
                    })
            };
            if let Err(error) = result {
                warnings.push(Warning::new(
                    "skill.global.download_failed",
                    skill.id.to_string(),
                    format!(
                        "not downloaded, so its agents keep what they had: {}",
                        error.what
                    ),
                ));
            }
        }
    }
    let live = global
        .skills()?
        .skills
        .into_iter()
        .map(|skill| skill.id.to_string())
        .collect::<BTreeSet<_>>();
    let changed = global.changed()?.keys().cloned().collect::<BTreeSet<_>>();
    let removed = global
        .config
        .disabled
        .iter()
        .filter(|id| !live.contains(*id) && !changed.contains(*id))
        .cloned()
        .collect::<Vec<_>>();
    global.forget_disabled(&removed)?;
    for issue in global.link()? {
        warnings.push(Warning::from(issue));
    }
    if let Err(error) = global.prune() {
        warnings
            .push(Warning::new(error.code, global.layout.all_downloads(), error.what).advisory());
    }
    Ok(())
}

fn external(skill: &GlobalSkill) -> Option<&crate::domain::skill::ExternalRef> {
    match &skill.source {
        crate::domain::skill::Source::External(source) => Some(source),
        _ => None,
    }
}
fn skills_at(repo: &Utf8Path, commit: Option<&str>) -> Result<Skills, Failure> {
    let Some(commit) = commit else {
        return Ok(Skills::new());
    };
    Ok(linked::folders(repo, commit, "skills")?
        .into_iter()
        .filter(|(id, _)| !id.starts_with('.'))
        .collect())
}
fn moved(before: &Skills, after: &Skills) -> Moved {
    let mut result = Moved::new();
    for (id, value) in after {
        match before.get(id) {
            None => {
                result.insert(id.clone(), Change::Added);
            }
            Some(old) if old != value => {
                result.insert(id.clone(), Change::Updated);
            }
            _ => {}
        }
    }
    for id in before.keys().filter(|id| !after.contains_key(*id)) {
        result.insert(id.clone(), Change::Removed);
    }
    result
}
pub(super) fn described(moved: &Moved) -> String {
    moved
        .iter()
        .map(|(id, change)| format!("{id} ({})", change.verb()))
        .collect::<Vec<_>>()
        .join(", ")
}
fn repository_busy(reason: &str) -> Failure {
    Failure::blocked(
        "skill.global.repository_busy",
        format!("the global repository cannot take a commit: {reason}"),
    )
    .expected("a branch checked out, with no merge or rebase to finish")
    .fix(FixAction::unsafe_(
        "skill.global.finish_git",
        "Finish or undo it with git, then sync again.",
    ))
}

/// Stands for a skill that changed after the last commit: it is not a git
/// object id, so it equals no id from any commit.
const UNCOMMITTED: &str = "not committed";

impl Global {
    /// What a sync would send, from what git already holds on this machine.
    /// `None` while no repository is linked.
    pub(super) fn pending(&self) -> Result<Option<Moved>, Failure> {
        let repo = self.layout.repo();
        if !linked::is_repository(&repo)? || linked::origin(&repo)?.is_none() {
            return Ok(None);
        }
        let head = linked::commit(&repo, "HEAD")?;
        let remote = linked::commit(&repo, linked::REMOTE_HEAD)?;
        let common = match (head.as_deref(), remote.as_deref()) {
            (Some(head), Some(remote)) => linked::common_ancestor(&repo, head, remote)?,
            _ => None,
        };
        let there = self.skills_at(common.as_deref())?;
        let theirs = self.skills_at(remote.as_deref())?;
        let mut here = self.skills_at(head.as_deref())?;
        self.correct(&mut here, &repo, head.as_deref())?;
        let mut waiting = moved(&there, &here);
        waiting.retain(|id, _| here.get(id) != theirs.get(id));
        Ok(Some(waiting))
    }

    /// Fold what has no commit yet into `here`, the way a sync would commit it.
    fn correct(
        &self,
        here: &mut Skills,
        repo: &Utf8Path,
        head: Option<&str>,
    ) -> Result<(), Failure> {
        let tracked = head
            .map(|commit| linked::files(repo, commit))
            .transpose()?
            .unwrap_or_default();
        // A `.git` straight in `skills/` makes the sync send nothing, so no
        // skill is held back by name there.
        let kept = if fs::exists(&self.layout.skills().join(".git"))? {
            BTreeSet::new()
        } else {
            self.kept_here(&tracked)?
        };
        for path in git::System.changed_paths(repo)? {
            let Some((id, _)) = path
                .as_str()
                .strip_prefix("skills/")
                .and_then(|rest| rest.split_once('/'))
            else {
                continue;
            };
            if id.is_empty()
                || id.starts_with('.')
                || kept.contains(id)
                || path.file_name() == Some(".env")
            {
                continue;
            }
            let dir = self.layout.skills().join(id);
            let present = fs::is_real_dir(&dir)? && !hash::holds_nothing(&dir).unwrap_or(false);
            if present {
                here.insert(id.to_owned(), UNCOMMITTED.to_owned());
            } else {
                here.remove(id);
            }
        }
        Ok(())
    }

    fn skills_at(&self, commit: Option<&str>) -> Result<Skills, Failure> {
        skills_at(&self.layout.repo(), commit)
    }
    fn kept_here(&self, head: &[Utf8PathBuf]) -> Result<BTreeSet<String>, Failure> {
        let skills = self.layout.skills();
        let mut kept = BTreeSet::new();
        if fs::exists(&skills.join(".git"))? {
            kept.insert("skills".to_owned());
            return Ok(kept);
        }
        if fs::is_real_dir(&skills)? {
            for entry in fs::read_dir(&skills)? {
                if conflict::own_repository(&entry, head) {
                    kept.insert(entry.file_name().unwrap_or_default().to_owned());
                }
            }
        }
        Ok(kept)
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/sync.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/global/pending.rs"]
mod pending_tests;
