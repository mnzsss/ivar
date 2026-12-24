//! What a command that changes global skills reports, and how it finishes.

use std::collections::BTreeSet;
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::domain::provider::Provider;
use crate::domain::skill::Source;
use crate::error::{Failure, Outcome, Report, Warning, WriteHuman};
use crate::git::linked;
use crate::infra::fs;
use crate::store::global::GlobalSkills;

use super::{Global, Issue, word};

/// What a command did to the skills it named.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Change {
    Created,
    Added,
    Updated,
    Removed,
    Detached,
    Enabled,
    Disabled,
}

impl Change {
    pub(super) fn verb(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Added => "added",
            Self::Updated => "updated",
            Self::Removed => "removed",
            Self::Detached => "detached",
            Self::Enabled => "enabled",
            Self::Disabled => "disabled",
        }
    }

    /// Whether the change is in the repository, which other machines only get
    /// once it is sent. A choice of this machine is not.
    fn is_in_repository(self) -> bool {
        matches!(
            self,
            Self::Created | Self::Added | Self::Updated | Self::Removed | Self::Detached
        )
    }
}

/// A skill a command changed.
#[derive(Debug, Clone, Serialize)]
pub struct ChangedSkill {
    pub id: String,
    /// Its folder in the global repository.
    pub path: Utf8PathBuf,
}

/// What a command that changes global skills did.
#[derive(Debug, Clone, Serialize)]
pub struct GlobalChange {
    pub root: Utf8PathBuf,
    pub change: Change,
    pub skills: Vec<ChangedSkill>,
    /// The skills that were already as asked.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unchanged: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    pub providers: BTreeSet<Provider>,
    /// Whether the repository has a change no other machine has.
    pub unsent: bool,
}

impl WriteHuman for GlobalChange {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let (verb, state) = match self.change {
            Change::Created => ("Created", "created"),
            Change::Added => ("Added", "added"),
            Change::Updated => ("Updated", "updated"),
            Change::Removed => ("Removed", "removed"),
            Change::Detached => ("Detached", "detached"),
            Change::Enabled => ("Enabled", "enabled"),
            Change::Disabled => ("Disabled", "disabled"),
        };
        for skill in &self.skills {
            if self.change == Change::Created {
                writeln!(
                    w,
                    "{verb} global skill `{}` at {}/SKILL.md",
                    skill.id, skill.path
                )?;
            } else {
                if self.change == Change::Added {
                    writeln!(w, "Added global skill `{}`.", skill.id)?;
                } else if self.change == Change::Updated {
                    writeln!(w, "Updated global skill `{}`.", skill.id)?;
                } else if self.change == Change::Removed {
                    writeln!(w, "Removed global skill `{}`.", skill.id)?;
                } else if self.change == Change::Detached {
                    writeln!(
                        w,
                        "Detached global skill `{}`: it no longer follows GitHub. Edit it at {}/SKILL.md",
                        skill.id, skill.path
                    )?;
                } else {
                    writeln!(w, "{verb} global skill `{}` on this machine.", skill.id)?;
                }
            }
        }
        for id in &self.added {
            writeln!(w, "Added global skill `{id}`, new in a category you chose.")?;
        }
        if self.change == Change::Updated && self.skills.is_empty() && self.unchanged.is_empty() {
            writeln!(w, "No global skill was updated.")?;
        }
        if self.change == Change::Updated && !self.unchanged.is_empty() {
            writeln!(
                w,
                "{} global skill(s) already up to date.",
                self.unchanged.len()
            )?;
        }
        // An update only counts them, above.
        let listed: &[String] = if self.change == Change::Updated {
            &[]
        } else {
            &self.unchanged
        };
        for id in listed {
            if self.change == Change::Added {
                writeln!(w, "Skipped `{id}`: a global skill already has this name.")?;
            } else if self.change == Change::Detached {
                writeln!(w, "Nothing to detach: global skill `{id}` is your own.")?;
            } else {
                writeln!(w, "Global skill `{id}` is already {state}.")?;
            }
        }
        if !self.skills.is_empty() || !self.added.is_empty() {
            let agents = self
                .providers
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(
                w,
                "Agents: {agents}. One that is running may need a new conversation to notice."
            )?;
        }
        if self.unsent {
            writeln!(
                w,
                "Run `ivar skill sync -g` to send it to your other machines."
            )?;
        }
        Ok(())
    }
}

/// The ids a command acted on.
#[derive(Debug, Default)]
pub(super) struct Done {
    pub(super) changed: Vec<String>,
    pub(super) unchanged: Vec<String>,
    pub(super) added: Vec<String>,
    pub(super) warnings: Vec<Warning>,
}

impl Global {
    /// Put the change in the folders of the agents and report it. The links
    /// are made when nothing changed too: that is what finishes a command an
    /// interruption stopped between the choice and the links.
    ///
    /// The problems shown are the ones of the skills the command named, and
    /// of the folders; the others are for `ivar skill doctor`. A problem is a
    /// warning and never undoes the change.
    pub(super) fn finish(self, change: Change, done: Done) -> Outcome<GlobalChange> {
        let issues = self.link()?;
        let named = |id: &str| {
            done.changed
                .iter()
                .chain(&done.unchanged)
                .chain(&done.added)
                .any(|n| n == id)
        };
        let mut warnings: Vec<Warning> = done.warnings;
        warnings.extend(
            issues
                .into_iter()
                .filter(|issue| issue.code == "skill.global.folder_failed" || named(&issue.subject))
                .map(Warning::from),
        );
        if change == Change::Enabled {
            // `link` makes no link for a skill it cannot read, so without this
            // the output would say that all went well.
            let skills = self.skills()?;
            for (id, reason) in skills.unreadable.iter().filter(|(id, _)| named(id)) {
                warnings.push(unreadable(id, reason, &self.layout.skill(id)));
            }
            warnings.extend(self.not_here(&skills, named)?);
        }
        let unsent = change.is_in_repository()
            && (!done.changed.is_empty() || !done.added.is_empty())
            // The skill exists by now: an error here is for `sync` to show.
            && !matches!(linked::origin(&self.layout.repo()), Ok(None));
        let skills = done
            .changed
            .into_iter()
            .map(|id| ChangedSkill {
                path: self.layout.skill(&id),
                id,
            })
            .collect();
        let added = done.added;
        if let Err(error) = self.prune() {
            warnings
                .push(Warning::new(error.code, self.layout.all_downloads(), error.what).advisory());
        }
        if let Ok(entries) = fs::read_dir(&self.layout.staging()) {
            for entry in entries {
                if entry
                    .file_name()
                    .is_some_and(|name| name.starts_with("removed-"))
                {
                    let _ = fs::remove_path(&entry);
                }
            }
        }
        Ok(Report::with_warnings(
            GlobalChange {
                root: self.layout.root().to_path_buf(),
                change,
                skills,
                unchanged: done.unchanged,
                added,
                providers: self.config.providers.clone(),
                unsent,
            },
            warnings,
        ))
    }
}

impl Global {
    /// A warning for each named skill from GitHub whose content no agent can
    /// get, because it is not on this machine.
    fn not_here(
        &self,
        skills: &GlobalSkills,
        named: impl Fn(&str) -> bool,
    ) -> Result<Vec<Warning>, Failure> {
        let scan = self.scan(skills)?;
        let changed = scan.changed(skills);
        Ok(skills
            .skills
            .iter()
            .filter(|skill| matches!(skill.source, Source::External(_)))
            .filter(|skill| {
                let id = skill.id.as_str();
                named(id)
                    && !changed.contains_key(id)
                    // The links already said why it cannot be read.
                    && !scan.unread.contains_key(id)
                    && scan.pinned(skill).is_none()
            })
            .map(|skill| Issue::not_downloaded(skill.id.as_str()).into())
            .collect())
    }
}

fn unreadable(id: &str, reason: &str, dir: &Utf8Path) -> Warning {
    Warning::new(
        "skill.unreadable",
        id,
        format!(
            "global skill `{id}` cannot be used: {reason}. Fix `{dir}/SKILL.md`, then run `ivar skill enable -g {}` again",
            word(id)
        ),
    )
}
