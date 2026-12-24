use crate::action::global::GlobalInitInput;
use crate::action::hall::InitInput;
use camino::Utf8PathBuf;
use clap::Args;

/// Arguments for `ivar init`.
///
/// `name` and `provider` stay plain strings here — validating them into
/// `HallName` / `Provider` needs `domain`, which `cli` may not import (see
/// layering table in `tests/static_checks/architecture.rs`). That validation is
/// `action::hall::init`'s job; this type only carries what clap parsed.
#[derive(Debug, Args)]
pub struct InitArgs {
    /// Directory to create the hall in. Defaults to the current directory.
    #[arg(default_value = ".")]
    pub path: Utf8PathBuf,

    /// The hall's name. Defaults to the target directory's name.
    #[arg(long)]
    pub name: Option<String>,

    /// The provider to record as the hall's sole available (and default)
    /// provider. Defaults to `claude-code`.
    ///
    /// With `--global`, an agent that gets the global skills; repeat it for
    /// more than one. The list replaces the one this machine had, and without
    /// it nothing changes.
    #[arg(long, action = clap::ArgAction::Append)]
    pub provider: Vec<String>,

    /// Run `git init -b main` in the hall root if it is not already inside a
    /// git repository.
    #[arg(long)]
    pub git: bool,

    /// Add an `origin` remote with this URL; implies `--git`. An existing
    /// `origin` with a different URL is refused, never overwritten.
    ///
    /// With `--global`, the git repository that keeps the global skills. This
    /// only links it: `ivar skill sync -g` downloads and sends.
    #[arg(long, value_name = "URL")]
    pub origin: Option<String>,

    /// Set up the global skills of this machine instead of a hall. They are in
    /// `~/.ivar/global/` and reach the chosen agents in every folder.
    #[arg(short, long)]
    pub global: bool,
}

impl From<InitArgs> for InitInput {
    fn from(args: InitArgs) -> Self {
        let InitArgs {
            path,
            name,
            provider,
            git,
            origin,
            global: _,
        } = args;
        Self {
            path,
            name,
            provider: provider.into_iter().next(),
            git,
            origin,
        }
    }
}

impl From<InitArgs> for GlobalInitInput {
    fn from(args: InitArgs) -> Self {
        let InitArgs {
            path,
            name,
            provider,
            git,
            origin,
            global: _,
        } = args;
        let hall_options = vec![
            ("a directory", path.as_str() != "."),
            ("--name", name.is_some()),
            ("--git", git),
        ];
        Self {
            providers: provider,
            origin,
            hall_options,
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cli/init.rs"]
mod tests;
