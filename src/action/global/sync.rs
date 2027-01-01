use std::collections::{BTreeMap, BTreeSet};
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::action::session::start::shell_quote;
use crate::domain::global::GlobalSkill;
use crate::domain::provider::Provider;
use crate::error::{Failure, FixAction, Outcome, Report, Warning, WriteHuman};
use crate::git::linked;
use crate::git::{self, PushOutcome};
use crate::infra::git_url::hide_credentials;

use super::commit::require_commit;
use super::instructions::{PATH, shared_at};
use super::receive::{clean_removed, put_back, receive};
use super::{Change, Global, Issue, conflict, undo, word};

pub(super) const ATTEMPTS: usize = 3;
pub(super) type Moved = BTreeMap<String, Change>;
pub(super) type Skills = BTreeMap<String, String>;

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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instructions: Option<InstructionsMoved>,
    pub providers: BTreeSet<Provider>,
}

/// What happened to the instructions, apart from the skills: a program that
/// reads those maps expects ids of skills in them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct InstructionsMoved {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub received: Option<Change>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sent: Option<Change>,
}

impl WriteHuman for GlobalSync {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let Some(origin) = self.origin.as_deref() else {
            return writeln!(
                w,
                "No repository is linked, so the global skills stay on this machine. To share them, link one: ivar init -g --origin <url>"
            );
        };
        let instructions = self.instructions.unwrap_or_default();
        let received = said(&self.received, instructions.received);
        let sent = said(&self.sent, instructions.sent);
        if received.is_empty() && sent.is_empty() {
            return writeln!(w, "The global skills here and in {origin} are the same.");
        }
        if !received.is_empty() {
            writeln!(w, "Received from {origin}: {received}")?;
        }
        if !sent.is_empty() {
            writeln!(w, "Sent to {origin}: {sent}")?;
        }
        if !received.is_empty() {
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
        // It may restore files, which undoing must not take for removed.
        put_back(&repo)?;
        // Before anything else reads `HEAD`.
        undo::recover(&global)?;
        undo::start(&repo)?;
        // Read before the first commit, which records what was removed here.
        let before = skills_at(&repo, linked::commit(&repo, "HEAD")?.as_deref())?;
        for attempt in 0..ATTEMPTS {
            let round = Round {
                origin,
                before: &before,
                attempt,
            };
            let refusal = match run_attempt(ctx, &mut global, &round, &mut arrived) {
                Ok(Turn::Again) => continue,
                Ok(Turn::Done(gave, new_warnings)) => {
                    sent.extend(gave);
                    warnings = new_warnings;
                    break;
                }
                Ok(Turn::Refused { empty, detail }) => Err((empty, detail)),
                Err(failure) => Ok(failure),
            };
            // The one place a sync stops. The failure is what stopped it, even
            // if this fails too: the journal stays, for the next sync.
            let _ = undo::stop(&global);
            return Err(match refusal {
                Ok(failure) if attempt > 0 && !arrived.received().is_empty() => {
                    after_receiving(failure)
                }
                Ok(failure) => failure,
                Err((empty, detail)) => refused(&repo, empty, detail),
            });
        }
        // What was sent stays sent. Left behind, the journal finds nothing to
        // undo.
        let _ = undo::finish(&repo);
        // Once, after the rounds: each of them commits twice.
        // What was sent stays sent, so a failure here must not hide it.
        match global.own_repositories() {
            Ok(more) => warnings.extend(more),
            Err(error) => {
                warnings.push(Warning::new(error.code, "skills", error.what).advisory());
            }
        }
    } else {
        settle(ctx, &mut global, &mut warnings)?;
    }
    let mut received = arrived.received();
    let instructions = InstructionsMoved {
        received: received.remove(PATH),
        sent: sent.remove(PATH),
    };
    let report = GlobalSync {
        root: global.layout.root().to_path_buf(),
        origin: origin.as_deref().map(hide_credentials),
        received,
        sent,
        instructions: (instructions != InstructionsMoved::default()).then_some(instructions),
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

/// How a round ended.
enum Turn {
    /// Another machine got there first.
    Again,
    Done(Moved, Vec<Warning>),
    /// The repository refused the push.
    Refused {
        empty: bool,
        detail: String,
    },
}

/// One round: take what the repository has and send what it lacks. What arrives goes into `arrived` at once, as it
/// stays installed whatever happens next.
fn run_attempt(
    ctx: &super::Ctx,
    global: &mut Global,
    round: &Round<'_>,
    arrived: &mut Arrived,
) -> Result<Turn, Failure> {
    let repo = global.layout.repo();
    // Refuses a `skills/` that is a link, before anything is committed from it.
    global.skills()?;
    require_commit(global)?;
    undo::advance(&repo)?;
    over_the_network(ctx, round.origin, "fetching the global skills", || {
        linked::fetch(&repo)
    })?;
    undo::join_arrived(&repo)?;
    undo::advance(&repo)?;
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
        return Ok(Turn::Again);
    };
    arrived.record(&old, &next);
    undo::advance(&repo)?;
    let after = skills_at(&repo, linked::commit(&repo, "HEAD")?.as_deref())?;
    clean_removed(global, round.before, &after);
    let mut warnings = Vec::new();
    if let Some(theirs) = theirs.as_deref() {
        warnings.extend(no_skills_folder(&repo, theirs)?);
    }
    settle(ctx, global, &mut warnings)?;
    require_commit(global)?;
    undo::advance(&repo)?;
    let mut sent = Moved::new();
    if linked::commit(&repo, "HEAD")? != theirs {
        let pushed = over_the_network(ctx, round.origin, "sending the global skills", || {
            linked::push(&repo)
        });
        let pushed = match pushed {
            Err(git::Error::Refused { detail, .. }) if detail.contains("[remote rejected]") => {
                let empty = theirs.is_none();
                return Ok(Turn::Refused { empty, detail });
            }
            pushed => pushed?,
        };
        match pushed {
            PushOutcome::Pushed => sent.extend(moved(
                &shared_at(&repo, theirs.as_deref())?,
                &shared_at(&repo, linked::commit(&repo, "HEAD")?.as_deref())?,
            )),
            PushOutcome::NonFastForward(_) if round.attempt + 1 < ATTEMPTS => {
                return Ok(Turn::Again);
            }
            PushOutcome::NonFastForward(detail) => return Err(sync_busy(detail)),
        }
    }
    Ok(Turn::Done(sent, warnings))
}

/// A repository that keeps its skills somewhere else looks like an empty one.
fn no_skills_folder(repo: &Utf8Path, theirs: &str) -> Result<Option<Warning>, Failure> {
    if !skills_at(repo, Some(theirs))?.is_empty() {
        return Ok(None);
    }
    let files = linked::files(repo, theirs)?;
    // A repository with the instructions is one ivar keeps: nothing is amiss.
    if files.iter().any(|path| path == PATH) || files.iter().all(|path| path.starts_with("skills"))
    {
        return Ok(None);
    }
    Ok(Some(
        Warning::new(
            "skill.global.no_skills_folder",
            "skills",
            "the repository has files, but not in `skills/`, where ivar keeps the global skills. The other files are left alone",
        )
        .advisory(),
    ))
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

/// The failure of a push the repository refused, said once the commits of the
/// sync are off the branch.
fn refused(repo: &Utf8Path, empty: bool, detail: String) -> Failure {
    if !has_unsent(repo).unwrap_or(true) {
        return refusal(detail).fix(
            FixAction::safe(
                "skill.global.sync_again",
                "When it refuses something a skill or the global instructions have, take it out. When it refuses the commits, for a private e-mail or a missing signature, correct your git settings. When it refuses for another reason, such as a protected branch or a quota, fix that in the repository. Then sync again.",
            )
            .command("ivar skill sync -g"),
        );
    }
    push_refused(repo, empty, detail)
}

/// Whether the branch has a commit the repository lacks.
fn has_unsent(repo: &Utf8Path) -> Result<bool, Failure> {
    let Some(head) = linked::commit(repo, "HEAD")? else {
        return Ok(false);
    };
    let Some(theirs) = linked::commit(repo, linked::REMOTE_HEAD)? else {
        return Ok(true);
    };
    Ok(linked::common_ancestor(repo, &head, &theirs)? != Some(head))
}

fn refusal(detail: String) -> Failure {
    Failure::failed(
        "skill.global.push_refused",
        "the repository refused what this machine sent",
    )
    .expected("skills and global instructions the repository accepts")
    .actual(detail)
}

/// The content may be in a commit made by hand that was not sent, where taking
/// it out of the skill does not reach: the way out drops those commits and keeps the files.
/// It goes back to the last commit both sides have, not to the tip of the
/// repository: that may move past what is in this copy before the command is
/// pasted, and the next commit would record what is missing as removed.
///
/// Only the branch goes back at first, and then just the entries the index
/// still has. Taking the whole index back would put in it what was taken out of
/// git, where no rule ignores it, and a command cut short right there would
/// leave it to be sent.
///
/// The script goes through `sh -c`, so that it can be pasted into any shell.
fn push_refused(repo: &Utf8Path, empty: bool, detail: String) -> Failure {
    let list = word(repo.join(".git/ivar-unsent").as_str());
    let repo = word(repo.as_str());
    let base = format!("git -C {repo} merge-base HEAD {}", linked::REMOTE_HEAD);
    // The index goes back too: an entry left in it for what is only in the
    // dropped commits would keep it in the next one as it was. The size is
    // asked because an empty list means every path to `git reset`.
    let back = format!(
        "git -C {repo} reset --soft \"$base\" && git -C {repo} diff-index --cached -z --name-only --diff-filter=d HEAD > {list} && {{ [ ! -s {list} ] || git -C {repo} --literal-pathspecs reset --quiet --pathspec-from-file={list} --pathspec-file-nul; }} && rm {list}"
    );
    // An empty repository may have commits by the time this is pasted.
    let command = if empty {
        format!(
            "if base=$({base} 2>/dev/null); then {back}; else git -C {repo} update-ref -d HEAD && git -C {repo} read-tree --empty; fi"
        )
    } else {
        format!("base=$({base}) && {{ {back}; }}")
    };
    // fish reads a `\` inside single quotes as an escape, unlike `sh`: each one
    // is written outside them, where both read it the same.
    let command = command
        .split('\\')
        .map(shell_quote)
        .collect::<Vec<_>>()
        .join(r"\\");
    refusal(detail).fix(
        FixAction::unsafe_(
            "skill.global.send_again",
            "When it refuses something a skill or the global instructions have, take it out. When it refuses the commits, for a private e-mail or a missing signature, correct your git settings. Then run this, so that the commits that were not sent become a new one, and sync again. When it refuses for another reason, such as a protected branch or a quota, fix that in the repository and sync again, without running this.",
        )
        .command(format!("sh -c {command}")),
    )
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
    let skills = global.skills()?;
    let scan = global.scan(&skills)?;
    let changed = scan.changed(&skills);
    let removed = global
        .config
        .disabled
        .iter()
        .filter(|id| {
            !skills.has(id) && !changed.contains_key(*id) && !scan.unread.contains_key(*id)
        })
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
    global.clear_removals();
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
pub(super) fn skills_at(repo: &Utf8Path, commit: Option<&str>) -> Result<Skills, Failure> {
    let Some(commit) = commit else {
        return Ok(Skills::new());
    };
    Ok(visible_skills(linked::folders(repo, commit, "skills")?))
}

pub(in crate::action) fn pinned_skill_folders(
    repo: &Utf8Path,
    commit: &str,
) -> Result<Skills, Failure> {
    Ok(visible_skills(linked::offline_folders(
        repo, commit, "skills",
    )?))
}

fn visible_skills(mut skills: Skills) -> Skills {
    skills.retain(|id, _| !id.starts_with('.'));
    skills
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
/// [`described`], with the instructions at the end. Empty when nothing moved.
pub(super) fn said(skills: &Moved, instructions: Option<Change>) -> String {
    let instructions =
        instructions.map(|change| format!("global instructions ({})", change.verb()));
    std::iter::once(described(skills))
        .filter(|text| !text.is_empty())
        .chain(instructions)
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn described(moved: &Moved) -> String {
    moved
        .iter()
        .map(|(id, change)| format!("{id} ({})", change.verb()))
        .collect::<Vec<_>>()
        .join(", ")
}
#[cfg(test)]
#[path = "../../../tests/unit/action/global/sync.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/global/sync_resumed.rs"]
mod resumed_tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/global/sync_refused.rs"]
mod refused_tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/global/left_git.rs"]
mod left_git_tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/global/sync_instructions.rs"]
mod instructions_tests;
