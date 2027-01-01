//! The global instructions: one file of the repository, linked to the place
//! each chosen agent reads its own from.

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::global::{Found, LinkPlan, Wanted, plan_links};
use crate::domain::provider::Provider;
use crate::error::Failure;
use crate::infra::fs;
use crate::store::harness_profile::receipt::{self, Kind};

use super::agents::apply;
use super::commit::has_git;
use super::{Global, Issue};

/// Whether the global instructions can be linked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Source {
    Absent,
    /// A plain file in a plain folder.
    Plain,
    /// There, but not safe to link, and why.
    Unsafe(String),
}

/// The instructions file of an agent.
#[derive(Debug)]
pub(super) struct Place {
    dir: Utf8PathBuf,
    name: String,
    chosen: bool,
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
            .unwrap_or_else(|failure| Source::Unsafe(failure.what))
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

    /// What each place needs, without changing anything on disk.
    pub(super) fn plan_instructions(&self) -> (Vec<PlacePlan>, Vec<Issue>) {
        let source = self.instructions_source();
        let file = self.layout.instructions();
        let mut issues = Vec::new();
        if let Source::Unsafe(why) = &source {
            issues.push(Issue::instructions_unsafe(&file, why));
        }
        // A profile that cannot be verified already stops every command that
        // writes, and says so.
        let Ok(held) = self.held_by_profile() else {
            return (Vec::new(), issues);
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

    /// The file of each agent. Two agents that lead to the same one are one
    /// place, chosen if either is.
    fn instruction_places(&self) -> Vec<Place> {
        let mut places: Vec<(Utf8PathBuf, Place)> = Vec::new();
        for provider in Provider::SELECTABLE {
            let path = self.home.join(provider.user_instructions_file());
            let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
                continue;
            };
            let real = real_path(&path);
            let chosen = self.config.providers.contains(&provider);
            match places.iter_mut().find(|(known, _)| *known == real) {
                Some((_, place)) => place.chosen |= chosen,
                None => places.push((
                    real,
                    Place {
                        dir: dir.to_owned(),
                        name: name.to_owned(),
                        chosen,
                    },
                )),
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
