//! The global skills of a person: opened for reading, or for changing, and
//! linked into the folders of the agents.

mod agents;
mod issue;

use camino::Utf8PathBuf;

use crate::domain::global::GlobalConfig;
use crate::error::{Failure, FixAction};
use crate::infra::fs;
use crate::store::global::{self as store, GlobalSkills};
use crate::store::layout::GlobalLayout;

use super::Ctx;

pub use agents::AgentFolder;
pub use issue::Issue;

const WAITING: &str = "waiting for another command that is changing the global skills";

/// The global skills of this machine, as one command sees them.
#[derive(Debug)]
pub struct Global {
    pub layout: GlobalLayout,
    pub config: GlobalConfig,
    /// The real path of the home directory, so a link made yesterday is
    /// recognised today even if the home has another name now.
    home: Utf8PathBuf,
    /// Held by a command that changes the skills; released on drop.
    _lock: Option<std::fs::File>,
}

impl Global {
    /// Open the global skills to read them. Creates nothing and waits for
    /// nobody: every change arrives through one `rename`, so a reader sees
    /// the old or the new state of each skill.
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
        fs::remove_path(&layout.staging())?;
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
