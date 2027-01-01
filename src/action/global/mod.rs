//! The global skills of a person: opened for reading, or for changing, and
//! linked into the folders of the agents.

mod add;
mod agents;
mod change;
mod clash;
mod commit;
mod conflict;
mod detach;
mod doctor;
mod downloads;
mod init;
mod instructions;
mod issue;
mod manage;
mod pending;
mod receive;
mod scope;
mod sync;
mod undo;
mod update;
mod view;

use std::collections::BTreeMap;

use camino::Utf8PathBuf;

use crate::domain::global::GlobalConfig;
use crate::domain::provider::Provider;
use crate::error::{Failure, FixAction};
use crate::infra::fs;
use crate::store::global::{self as store, GlobalSkills};
use crate::store::harness_profile::state::{self, Pause};
use crate::store::layout::GlobalLayout;

use super::Ctx;

pub use add::add;
pub use agents::AgentFolder;
pub use agents::folders_to_write;
pub use change::{Change, ChangedSkill, GlobalChange};
pub use detach::detach;
pub use doctor::{DoctorOutcome as GlobalDoctorOutcome, doctor, problems_beside_hall};
pub use init::{GlobalInitInput, GlobalInitOutcome, init as initialize};
pub use issue::Issue;
pub use manage::{create, disable, enable, remove};
pub(crate) use scope::global_fix;
pub use scope::{global_command, hall_to_change, shows_global};
pub(super) use sync::pinned_skill_folders;
pub use sync::{GlobalSync, InstructionsMoved, sync};
pub use update::update;
pub use view::{
    GlobalEntry, GlobalList, GlobalStatus, GlobalView, State, list, status, status_beside_hall,
    view_beside_hall,
};

const WAITING: &str = "waiting for another command that is changing the global skills";

fn refuse_hall_options(options: &[(&str, bool)]) -> Result<(), Failure> {
    let given = options
        .iter()
        .filter_map(|(name, set)| set.then_some(*name))
        .collect::<Vec<_>>()
        .join(" and ");
    if given.is_empty() {
        return Ok(());
    }
    Err(Failure::blocked(
        "skill.global.hall_option",
        format!("{given} cannot be used with --global: a global skill belongs to no hall"),
    )
    .expected("one scope")
    .actual(format!("--global with {given}"))
    .fix(FixAction::safe(
        "skill.global.choose_scope",
        format!("Leave out {given} for the global skills, or --global for a hall."),
    )))
}

fn not_found(id: &str) -> Failure {
    Failure::blocked(
        "skill.not_found",
        format!("no global skill is named `{id}`"),
    )
    .expected("the name of a global skill")
    .fix(
        FixAction::safe("skill.list", "List the global skills to find the name.")
            .command("ivar skill list -g"),
    )
}

pub(in crate::action) fn command(verb: &str, id: &str) -> String {
    format!(
        "ivar skill {verb} -g {}",
        if id.starts_with('-') {
            format!("-- {}", word(id))
        } else {
            word(id)
        }
    )
}

/// `text` as one shell word, quoted only when it has to be.
pub(crate) fn word(text: &str) -> String {
    if !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
    {
        text.to_owned()
    } else {
        crate::action::session::start::shell_quote(text)
    }
}

/// The global skills of this machine, as one command sees them.
#[derive(Debug)]
pub struct Global {
    pub layout: GlobalLayout,
    pub config: GlobalConfig,
    /// The real path of the home directory, so a link made yesterday is
    /// recognised today even if the home has another name now.
    home: Utf8PathBuf,
    /// The settings folders the environment names instead of the usual ones.
    config_roots: BTreeMap<Provider, Utf8PathBuf>,
    /// Held by a command that changes the skills; released on drop.
    _lock: Option<fs::Lock>,
}

impl Global {
    /// Replace this machine's provider choices while retaining disabled skills.
    pub fn configure(&mut self, config: GlobalConfig) -> Result<(), Failure> {
        if self.config != config {
            store::write_config(&self.layout, &config)?;
            self.config = config;
        }
        Ok(())
    }

    /// Whether a folder of the repository has this name, a skill that cannot
    /// be read included.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the skills cannot be listed.
    fn taken(&self, id: &str) -> Result<bool, Failure> {
        Ok(fs::read_symlink(&self.layout.skill(id))? != fs::SymlinkTarget::Absent)
    }

    /// Forget the choice to disable these skills.
    fn forget_disabled(&mut self, ids: &[String]) -> Result<(), Failure> {
        let mut config = self.config.clone();
        for id in ids {
            config.disabled.remove(id);
        }
        self.configure(config)
    }

    /// Open the global skills to read them. Creates nothing and waits for
    /// nobody. A command swaps each skill with one `rename`, but a sync changes
    /// files through git, so a read in the middle of one can see a skill with
    /// files of both sides.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] without a home directory, or if the choices of
    /// this machine cannot be read.
    pub fn read(ctx: &Ctx) -> Result<Self, Failure> {
        let home = real_home(ctx)?;
        let layout = GlobalLayout::at(&home);
        let config = store::read_config(&layout)?.unwrap_or_default();
        Ok(Self {
            layout,
            config,
            home,
            config_roots: ctx.config_roots().clone(),
            _lock: None,
        })
    }

    /// Open the global skills to change them. One command at a time: a later
    /// one waits until this value is dropped.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] without a home directory, or if the lock, the
    /// folders or the choices of this machine cannot be set up.
    pub fn write(ctx: &Ctx) -> Result<Self, Failure> {
        let home = real_home(ctx)?;
        let layout = GlobalLayout::at(&home);
        let lock = match fs::try_lock_exclusive(&layout.lock())? {
            Some(lock) => lock,
            None => {
                ctx.progress().step(WAITING);
                let lock = fs::lock_exclusive(&layout.lock());
                ctx.progress().clear();
                lock?
            }
        };
        // Only with the lock: it is what an interrupted command left, and
        // nobody else is putting something together now.
        if state::journal_pending(&layout) {
            return Err(crate::action::harness_profile::recovery());
        }
        if let Some(pause) = state::skills_paused(&layout) {
            let message = match pause {
                Pause::ManagedSkills(ids) => format!(
                    "a harness profile manages these global skills: {}",
                    ids.into_iter().collect::<Vec<_>>().join(", ")
                ),
                Pause::Unverified => "the active harness profile could not be verified".to_owned(),
            };
            return Err(
                Failure::blocked("skill.global.profile_active", message).fix(
                    FixAction::safe(
                        "profile.rollback",
                        "Review rolling back the active profile.",
                    )
                    .command("ivar profile rollback"),
                ),
            );
        }
        recover_staging(&layout)?;
        fs::ensure_dir(&layout.skills())?;
        let config = match store::read_config(&layout)? {
            Some(config) => config,
            None => {
                let config = GlobalConfig::default();
                store::write_config(&layout, &config)?;
                config
            }
        };
        Ok(Self {
            layout,
            config,
            home,
            config_roots: ctx.config_roots().clone(),
            _lock: Some(lock),
        })
    }

    /// The skills of the global repository.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the skills cannot be listed.
    pub fn skills(&self) -> Result<GlobalSkills, Failure> {
        store::read_skills(&self.layout.skills())
    }
}

fn recover_staging(layout: &GlobalLayout) -> Result<(), Failure> {
    let staging = layout.staging();
    match fs::read_symlink(&staging)? {
        fs::SymlinkTarget::Absent => return Ok(()),
        fs::SymlinkTarget::Target(_) => {
            fs::remove_path(&staging)?;
            return Ok(());
        }
        fs::SymlinkTarget::NotASymlink if !fs::is_real_dir(&staging)? => {
            fs::remove_path(&staging)?;
            return Ok(());
        }
        fs::SymlinkTarget::NotASymlink => {}
    }
    for entry in fs::read_dir(&staging)? {
        let keep = entry
            .file_name()
            .is_some_and(|name| name.starts_with("removed-"))
            && fs::is_real_dir(&entry).unwrap_or(false);
        if !keep {
            fs::remove_path(&entry)?;
        }
    }
    // Keep the directory inode stable for sessions that already have a grant.
    Ok(())
}

fn real_home(ctx: &Ctx) -> Result<Utf8PathBuf, Failure> {
    let no_home = || {
        Failure::blocked(
            "skill.global.no_home",
            "global skills need a home directory, and none was found",
        )
        .expected("$HOME set to an absolute path")
        .fix(FixAction::safe(
            "skill.global.set_home",
            "Set $HOME to your home directory.",
        ))
    };
    let home = ctx.home().ok_or_else(no_home)?;
    Ok(fs::canonicalize(home)?)
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/mod.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/global/fixture.rs"]
mod fixture;
