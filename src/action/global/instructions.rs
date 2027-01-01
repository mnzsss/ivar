//! The global instructions: one file of the repository, linked to the place
//! each chosen agent reads its own from.

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::global::{Found, LinkPlan, Wanted, plan_links};
use crate::domain::provider::Provider;
use crate::error::Failure;
use crate::git::linked;
use crate::infra::fs;
use crate::store::harness_profile::receipt::{self, Kind};

use super::agents::apply;
use super::commit::has_git;
use super::sync::{Skills, skills_at};
use super::{Global, Issue};

/// The instructions in the repository, and their key beside the skills in
/// what a sync compares: no id of a skill has a `/`.
pub(super) const PATH: &str = "instructions/AGENTS.md";

/// Everything a sync exchanges as of `commit`: the skills, and the
/// instructions under [`PATH`].
pub(super) fn shared_at(repo: &Utf8Path, commit: Option<&str>) -> Result<Skills, Failure> {
    let mut shared = skills_at(repo, commit)?;
    if let Some(commit) = commit
        && let Some(blob) = linked::blob(repo, commit, PATH)?
    {
        shared.insert(PATH.to_owned(), blob);
    }
    Ok(shared)
}

/// Whether the global instructions can be linked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Source {
    Absent,
    /// A plain file in a plain folder.
    Plain,
    /// There, but not safe to link, and why.
    Unsafe(String),
    /// Nobody can tell what is there, and why.
    Unreadable(String),
}

/// The instructions file of an agent.
#[derive(Debug)]
pub(super) struct Place {
    dir: Utf8PathBuf,
    name: String,
    chosen: bool,
    /// The file Codex reads instead of this one, when it is there.
    hidden_by: Option<Utf8PathBuf>,
}

impl Place {
    pub(super) fn path(&self) -> Utf8PathBuf {
        self.dir.join(&self.name)
    }
}

/// What one place needs, or why it could not be looked at.
type PlacePlan = (Place, Result<LinkPlan, fs::Error>);

impl Global {
    pub(super) fn instructions_source(&self) -> Source {
        self.read_source()
            .unwrap_or_else(|failure| Source::Unreadable(failure.what))
    }

    fn read_source(&self) -> Result<Source, Failure> {
        let file = self.layout.instructions();
        let folder = self.layout.repo().join("instructions");
        let linked_folder = match fs::read_symlink(&folder)? {
            fs::SymlinkTarget::Absent => return Ok(Source::Absent),
            fs::SymlinkTarget::NotASymlink if !fs::is_real_dir(&folder)? => {
                return Ok(Source::Absent);
            }
            fs::SymlinkTarget::NotASymlink => false,
            fs::SymlinkTarget::Target(_) => true,
        };
        let why = match fs::read_symlink(&file)? {
            fs::SymlinkTarget::Absent => return Ok(Source::Absent),
            _ if linked_folder => "`instructions/` is a link",
            fs::SymlinkTarget::Target(_) => "it is a link",
            fs::SymlinkTarget::NotASymlink if !fs::is_file(&file)? => "it is not a file",
            fs::SymlinkTarget::NotASymlink if has_git(&folder)? => {
                "`instructions/` is a git repository of its own"
            }
            fs::SymlinkTarget::NotASymlink => return Ok(Source::Plain),
        };
        Ok(Source::Unsafe(why.to_owned()))
    }

    /// The path a sync commits for the instructions: there to send, or gone
    /// and still in git, as `known` to the last commit or to the index.
    pub(super) fn instructions_to_commit<'a>(
        &self,
        mut known: impl Iterator<Item = &'a Utf8PathBuf>,
    ) -> Option<Utf8PathBuf> {
        let path = Utf8PathBuf::from(PATH);
        match self.instructions_source() {
            Source::Plain => Some(path),
            Source::Absent => known.any(|known| *known == path).then_some(path),
            Source::Unsafe(_) | Source::Unreadable(_) => None,
        }
    }

    /// What each place needs, without changing anything on disk.
    pub(super) fn plan_instructions(&self) -> (Vec<PlacePlan>, Vec<Issue>) {
        let source = self.instructions_source();
        let file = self.layout.instructions();
        let mut issues = Vec::new();
        match &source {
            Source::Unsafe(why) => issues.push(Issue::instructions_unsafe(&file, why)),
            // No ground to move or remove a link.
            Source::Unreadable(why) => {
                issues.push(Issue::instructions_unchecked(&file, why));
                return (Vec::new(), issues);
            }
            Source::Absent | Source::Plain => {}
        }
        let held = match self.held_by_profile() {
            Ok(held) => held,
            Err(failure) => {
                let profile = self.layout.root().join("profile");
                issues.push(Issue::instructions_unchecked(&profile, &failure.what));
                return (Vec::new(), issues);
            }
        };
        let mut plans = Vec::new();
        for place in self.instruction_places() {
            let path = place.path();
            let wanted = source == Source::Plain && place.chosen;
            if held.contains(&real_path(&path)) {
                if wanted {
                    issues.push(Issue::instructions_profile(&path));
                }
                continue;
            }
            if wanted
                && let Some(other) = &place.hidden_by
                && other.symlink_metadata().is_ok()
            {
                issues.push(Issue::instructions_hidden(&path, other));
            }
            let plan = match look(&path) {
                Ok(found) => Ok(plan_place(
                    self.layout.root(),
                    &file,
                    &place.name,
                    wanted,
                    found,
                )),
                Err(error) if wanted => Err(error),
                // Nothing was asked of this place, so it is no news.
                Err(_) => continue,
            };
            if plan.as_ref().is_ok_and(|plan| !plan.taken.is_empty()) {
                issues.push(Issue::instructions_taken(&path, &file));
            }
            plans.push((place, plan));
        }
        (plans, issues)
    }

    /// Put the link to the global instructions where it belongs, and take it
    /// away where it does not. One agent never stops the others.
    pub(super) fn link_instructions(&self) -> Vec<Issue> {
        let (plans, mut issues) = self.plan_instructions();
        for (place, plan) in plans {
            if let Err(error) = plan.and_then(|plan| apply(&place.dir, &plan)) {
                issues.push(Issue::instructions_failed(&place.path(), error));
            }
        }
        issues
    }

    /// The files of each agent: the one in the home folder, and the one in
    /// the folder its settings variable names. The variable can differ from
    /// one terminal to the next, so both are linked. Two agents that lead to
    /// the same file are one place, chosen if either is.
    fn instruction_places(&self) -> Vec<Place> {
        let mut places: Vec<(Utf8PathBuf, Place)> = Vec::new();
        for provider in Provider::SELECTABLE {
            let default = self.home.join(provider.user_instructions_file());
            let configured = self
                .config_roots
                .get(&provider)
                .zip(default.file_name())
                .map(|(root, name)| root.join(name));
            let read = configured.as_ref().unwrap_or(&default).clone();
            let chosen = self.config.providers.contains(&provider);
            for path in std::iter::once(default).chain(configured) {
                let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
                    continue;
                };
                let hidden_by = (provider == Provider::Codex && path == read)
                    .then(|| dir.join("AGENTS.override.md"));
                let real = real_path(&path);
                match places.iter_mut().find(|(known, _)| *known == real) {
                    Some((_, place)) => {
                        place.chosen |= chosen;
                        place.hidden_by = place.hidden_by.take().or(hidden_by);
                    }
                    None => places.push((
                        real,
                        Place {
                            dir: dir.to_owned(),
                            name: name.to_owned(),
                            chosen,
                            hidden_by,
                        },
                    )),
                }
            }
        }
        places.into_iter().map(|(_, place)| place).collect()
    }

    /// The instructions files the active harness profile installed.
    fn held_by_profile(&self) -> Result<BTreeSet<Utf8PathBuf>, Failure> {
        Ok(receipt::read_installed(&self.layout)?
            .into_iter()
            .flat_map(|installed| installed.receipt.targets)
            .filter(|target| target.kind == Kind::Instructions)
            .map(|target| real_path(&target.path))
            .collect())
    }
}

/// `path` with its folder resolved. The name stays: the file itself may be a
/// link.
fn real_path(path: &Utf8Path) -> Utf8PathBuf {
    path.parent()
        .zip(path.file_name())
        .and_then(|(dir, name)| Some(fs::canonicalize(dir).ok()?.join(name)))
        .unwrap_or_else(|| path.to_owned())
}

/// What is at `path`, if anything.
fn look(path: &Utf8Path) -> Result<Option<Found>, fs::Error> {
    Ok(match fs::read_symlink(path)? {
        fs::SymlinkTarget::Absent => None,
        fs::SymlinkTarget::NotASymlink => Some(Found::Other),
        fs::SymlinkTarget::Target(target) => Some(Found::Link(target)),
    })
}

/// [`plan_links`] for one name. People link their agents by hand to other
/// files of this repository, such as `profile/common.md`. Such a link is
/// replaced once there are instructions to put there, and never removed: the
/// agent would be left with none. So only the exact link to `source` goes.
fn plan_place(
    root: &Utf8Path,
    source: &Utf8Path,
    name: &str,
    wanted: bool,
    found: Option<Found>,
) -> LinkPlan {
    if !wanted && found != Some(Found::Link(source.to_owned())) {
        return LinkPlan::default();
    }
    let wanted: BTreeMap<String, Wanted> = wanted
        .then(|| (name.to_owned(), Wanted::Link(source.to_owned())))
        .into_iter()
        .collect();
    let found: BTreeMap<String, Found> = found
        .map(|found| (name.to_owned(), found))
        .into_iter()
        .collect();
    plan_links(root, &wanted, &found)
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/instructions.rs"]
mod tests;
