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

use super::{Change, Global, Issue, conflict};

const ATTEMPTS: usize = 3;
pub(super) type Moved = BTreeMap<String, Change>;
type Skills = BTreeMap<String, String>;

/// The skills that arrived over all the rounds of a sync.
#[derive(Default)]
struct Arrived {
    ids: BTreeSet<String>,
    /// Those of `ids` this machine had, as they were before the first arrival.
    first: Skills,
    /// Those of `ids` still here, as the last arrival left them.
    last: Skills,
}

impl Arrived {
    fn record(&mut self, old: &Skills, next: &Skills) {
        for id in moved(old, next).into_keys() {
            if self.ids.insert(id.clone())
                && let Some(tree) = old.get(&id)
            {
                self.first.insert(id.clone(), tree.clone());
            }
            match next.get(&id) {
                Some(tree) => self.last.insert(id, tree.clone()),
                None => self.last.remove(&id),
            };
        }
    }

    /// What changed in the end, whatever happened between the rounds.
    fn received(&self) -> Moved {
        moved(&self.first, &self.last)
    }
}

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
    let mut arrived = Arrived::default();
    let mut sent = Moved::new();
    let mut warnings = Vec::new();
    if let Some(origin) = origin.as_deref() {
        // Read before the first commit, which records what was removed here.
        let before = skills_at(&repo, linked::commit(&repo, "HEAD")?.as_deref())?;
        for attempt in 0..ATTEMPTS {
            let round = Round {
                origin,
                before: &before,
                attempt,
            };
            let outcome =
                run_attempt(ctx, &mut global, &round, &mut arrived).map_err(|failure| {
                    if attempt > 0 && !arrived.received().is_empty() {
                        after_receiving(failure)
                    } else {
                        failure
                    }
                })?;
            let Some((gave, new_warnings)) = outcome else {
                continue;
            };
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
        received: arrived.received(),
        sent,
        providers: global.config.providers.clone(),
    };
    Ok(Report::with_warnings(report, warnings))
}

/// What one round of a sync works from.
struct Round<'a> {
    origin: &'a str,
    /// The skills of `HEAD` before the sync committed anything.
    before: &'a Skills,
    attempt: usize,
}

/// One round: take what the repository has and send what it lacks. `None`
/// asks for another one. What arrives goes into `arrived` at once, as it
/// stays installed whatever happens next.
fn run_attempt(
    ctx: &super::Ctx,
    global: &mut Global,
    round: &Round<'_>,
    arrived: &mut Arrived,
) -> Result<Option<(Moved, Vec<Warning>)>, Failure> {
    let repo = global.layout.repo();
    // Refuses a `skills/` that is a link, before anything is committed from it.
    global.skills()?;
    require_commit(global)?;
    over_the_network(ctx, round.origin, "fetching the global skills", || {
        linked::fetch(&repo)
    })?;
    let head = linked::commit(&repo, "HEAD")?;
    let theirs = linked::commit(&repo, linked::REMOTE_HEAD)?;
    let Some((old, next)) = receive(
        global,
        &repo,
        head.as_deref(),
        theirs.as_deref(),
        round.attempt,
    )?
    else {
        return Ok(None);
    };
    arrived.record(&old, &next);
    let after = skills_at(&repo, linked::commit(&repo, "HEAD")?.as_deref())?;
    clean_removed(global, round.before, &after);
    let mut warnings = Vec::new();
    settle(ctx, global, &mut warnings)?;
    require_commit(global)?;
    let mut sent = Moved::new();
    if linked::commit(&repo, "HEAD")? != theirs {
        let pushed = over_the_network(ctx, round.origin, "sending the global skills", || {
            linked::push(&repo)
        });
        match pushed? {
            PushOutcome::Pushed => sent.extend(moved(
                &skills_at(&repo, theirs.as_deref())?,
                &skills_at(&repo, linked::commit(&repo, "HEAD")?.as_deref())?,
            )),
            PushOutcome::NonFastForward(_) if round.attempt + 1 < ATTEMPTS => return Ok(None),
            PushOutcome::NonFastForward(detail) => return Err(sync_busy(detail)),
        }
    }
    Ok(Some((sent, warnings)))
}

fn over_the_network<T>(ctx: &super::Ctx, origin: &str, step: &str, call: impl FnOnce() -> T) -> T {
    ctx.progress().step(step);
    // The line redraws itself, and would cover what ssh asks on the terminal.
    if is_ssh(origin) {
        ctx.progress().clear();
    }
    let result = call();
    ctx.progress().clear();
    result
}

/// Whether git reaches `address` through ssh.
fn is_ssh(address: &str) -> bool {
    !Utf8Path::new(address).is_absolute()
        && !["http://", "https://", "file://"]
            .iter()
            .any(|scheme| address.starts_with(scheme))
}

/// A refusal of a later round cannot say that nothing arrived.
fn after_receiving(failure: Failure) -> Failure {
    if failure.actual.as_deref() != Some(conflict::UNTOUCHED) {
        return failure;
    }
    failure.actual("what was received before this is installed, and nothing was sent")
}

fn receive(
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
        return Err(conflict::not_a_folder(repo.as_str()));
    }
    // Set only when each side has a commit the other lacks. A merge of
    // anything else would be a new commit on every sync.
    let mut diverged = None;
    if let Some(head) = head {
        let common = linked::common_ancestor(repo, head, theirs)?;
        if common.as_deref() == Some(theirs) {
            return Ok(Some(unmoved));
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
        if common.as_deref() != Some(head) {
            diverged = Some(head);
        }
    }
    let old = skills_at(repo, head)?;
    let stage = fs::TempDir::new_in(&global.layout.staging())?;
    let git_dir = repo.join(".git");
    let system = git::System;
    system.prune_worktrees(&git_dir)?;
    let entered = assemble(global, repo, &stage.path().join("repo"), diverged, theirs)
        .map(|next| (system.fast_forward_to(repo, &next), next));
    // Whatever happened, git must not go on listing this folder.
    let _ = fs::remove_path(stage.path());
    let _ = system.prune_worktrees(&git_dir);
    let (forwarded, next) = entered?;
    if let Err(error) = forwarded {
        if attempt + 1 == ATTEMPTS {
            return Err(Failure::from(error));
        }
        return Ok(None);
    }
    let new = global.skills_at(Some(&next))?;
    Ok(Some((old, new)))
}

/// Put together, in a worktree of its own, the commit this machine moves to:
/// `theirs`, merged into `ours` when there is something of ours to keep.
fn assemble(
    global: &Global,
    repo: &Utf8Path,
    worktree: &Utf8Path,
    ours: Option<&str>,
    theirs: &str,
) -> Result<String, Failure> {
    let system = git::System;
    system.add_detached_worktree(&repo.join(".git"), worktree, ours.unwrap_or(theirs))?;
    if let Some(ours) = ours
        && let Err(error) = linked::merge(worktree, theirs, "chore(skills): Sync global skills")
    {
        let conflicts = system.conflicts(worktree)?;
        if conflicts.is_empty() {
            return Err(Failure::from(error));
        }
        let paths = conflict_paths(repo, &conflicts, Some(ours), theirs)?;
        return Err(global.conflict(ours, &paths));
    }
    let next = system.head_commit(worktree)?;
    let checked = linked::files(repo, &next)?;
    if let Some(pair) = crate::domain::global::same_names(&checked).first() {
        return Err(conflict::same_name(pair, repo.as_str()));
    }
    Ok(next)
}

/// Take away what is left of the skills `after` does not have: git keeps a
/// folder that holds something it does not track.
fn clean_removed(global: &Global, before: &Skills, after: &Skills) {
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
        // Neither a skill before nor holding a leftover: somebody just made it.
        if before.contains_key(id) || has_leftover(&entry) {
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
fn clean_folder(dir: &Utf8Path) {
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

fn settle(
    ctx: &super::Ctx,
    global: &mut Global,
    warnings: &mut Vec<Warning>,
) -> Result<(), Failure> {
    let skills = global.skills()?;
    for (id, reason) in skills.unreadable {
        let issue = Issue::unreadable(&id, &global.layout.skill(&id), &reason);
        warnings.push(Warning::from(issue));
    }
    let mut github = super::downloads::GitHub::default();
    for skill in skills.skills {
        if let Some(source) = external(&skill) {
            let result = if let Some(commit) = skill.commit() {
                global.download(
                    ctx,
                    &mut github.downloads,
                    skill.id.as_str(),
                    source,
                    commit,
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
/// The skill a path under `skills/` belongs to.
pub(super) fn skill_of(path: &Utf8Path) -> Option<&str> {
    let rest = path.as_str().strip_prefix("skills/")?;
    let (id, _) = rest.split_once('/').unwrap_or((rest, ""));
    (!id.is_empty()).then_some(id)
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
pub(super) fn moved(before: &Skills, after: &Skills) -> Moved {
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

impl Global {
    pub(super) fn skills_at(&self, commit: Option<&str>) -> Result<Skills, Failure> {
        skills_at(&self.layout.repo(), commit)
    }
    pub(super) fn kept_here(&self, head: &[Utf8PathBuf]) -> Result<BTreeSet<String>, Failure> {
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
#[path = "../../../tests/unit/action/global/sync_resumed.rs"]
mod resumed_tests;
