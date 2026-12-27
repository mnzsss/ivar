//! Local harness profile commands.

use clap::{Args, Subcommand, ValueEnum};

use crate::action::harness_profile::{ImportInput, Include};

#[derive(Debug, Subcommand)]
pub enum ProfileCommand {
    /// Preview selected local assets and confirm their export to the linked Git clone.
    Import(ImportArgs),
    /// Recover an interrupted profile operation.
    Recover,
    /// Show what restoring a pinned revision would change, without changing it.
    Preview(PreviewArgs),
    /// Restore the profile shown in a preview.
    Apply {
        /// Fingerprint shown by profile preview.
        #[arg(value_name = "fingerprint")]
        fingerprint: String,
    },
    /// Preview or confirm reversal of the last activation.
    Rollback {
        /// Fingerprint shown by profile rollback.
        #[arg(value_name = "fingerprint")]
        fingerprint: Option<String>,
    },
}

#[derive(Debug, Args)]
pub struct PreviewArgs {
    /// Local commit, branch or fetched ref of the linked global repository.
    #[arg(value_name = "ref")]
    pub revision: String,
}

#[derive(Debug, Args)]
pub struct ImportArgs {
    /// Asset category to export. Repeat to include more than one.
    #[arg(long, value_enum, value_name = "kind")]
    include: Vec<Kind>,

    /// Explicit local SessionStart script for claude-code or codex.
    #[arg(long, value_name = "provider=path")]
    session_start_script: Vec<String>,

    /// Confirm the same selection and fingerprint shown in a preview.
    #[arg(long, value_name = "fingerprint")]
    expect: Option<String>,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum Kind {
    Instructions,
    Skills,
    Models,
    SessionStart,
}

impl From<ImportArgs> for ImportInput {
    fn from(value: ImportArgs) -> Self {
        let ImportArgs {
            include,
            session_start_script,
            expect,
        } = value;
        Self {
            include: include
                .into_iter()
                .map(|kind| match kind {
                    Kind::Instructions => Include::Instructions,
                    Kind::Skills => Include::Skills,
                    Kind::Models => Include::Models,
                    Kind::SessionStart => Include::SessionStart,
                })
                .collect(),
            session_start_scripts: session_start_script,
            expect,
        }
    }
}
