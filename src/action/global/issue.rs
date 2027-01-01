//! What could not be done for the global skills, without stopping the rest.

use super::command;
use crate::error::{Failure, Warning};
use crate::infra::fs;
use camino::Utf8Path;

/// One thing the links of an agent could not get right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub code: &'static str,
    /// What it is about: a skill, a folder or a file.
    pub subject: String,
    pub what: String,
    pub fix: String,
}

impl From<Issue> for Warning {
    fn from(issue: Issue) -> Self {
        Warning::new(
            issue.code,
            issue.subject,
            format!("{}. {}", issue.what, issue.fix),
        )
    }
}

impl Issue {
    pub(super) fn changed(id: &str, dir: &Utf8Path) -> Self {
        Self {
            code: "skill.global.changed",
            subject: id.to_owned(),
            what: format!("`{id}` was changed on this machine, so its agents keep that version"),
            fix: format!(
                "To make the changes part of the global skills, run `{}`. To drop them, delete `{dir}` and run `ivar skill sync -g`",
                command("detach", id)
            ),
        }
    }
}

impl From<Issue> for crate::domain::finding::Finding {
    fn from(issue: Issue) -> Self {
        crate::domain::finding::Finding::new(issue.code, issue.subject, issue.what, issue.fix)
    }
}

impl Issue {
    pub(super) fn unreadable(id: &str, dir: &Utf8Path, reason: &str) -> Self {
        Self {
            code: "skill.unreadable",
            subject: id.to_owned(),
            what: format!("global skill `{id}` cannot be used: {reason}"),
            fix: format!(
                "Fix `{dir}/SKILL.md`, or delete the skill and its folder with `{}`",
                command("remove", id)
            ),
        }
    }
    pub(super) fn unpinned(id: &str, repo: &str) -> Self {
        Self { code: "skill.global.unpinned", subject: id.into(), what: format!("`{id}` does not say which version of {repo} it is"), fix: "Run `ivar skill sync -g` to install the current one and record it for every machine".into() }
    }
    pub(super) fn not_downloaded(id: &str) -> Self {
        Self {
            code: "skill.global.not_downloaded",
            subject: id.into(),
            what: format!("the version of `{id}` the repository asks for is not on this machine"),
            fix: "Run `ivar skill sync -g` to download it".into(),
        }
    }
}

impl Issue {
    pub(super) fn download_unreadable(id: &str, dir: &Utf8Path, failure: &Failure) -> Self {
        Self {
            code: "skill.global.download_unreadable",
            subject: id.to_owned(),
            what: format!(
                "what was downloaded for `{id}` cannot be read: {}",
                failure.what
            ),
            fix: format!("Give yourself read access to `{dir}`, then run the command again"),
        }
    }
    /// [`Issue::download_unreadable`] when `downloads/` itself cannot be
    /// listed.
    pub(super) fn downloads_unlisted(id: &str, downloads: &Utf8Path, failure: &Failure) -> Self {
        Self {
            fix: format!("Make `{downloads}` a folder you can read, then run the command again"),
            ..Self::download_unreadable(id, downloads, failure)
        }
    }
    pub(super) fn link_stale(path: &Utf8Path) -> Self {
        Self {
            code: "skill.global.link_stale",
            subject: path.to_string(),
            what: format!("`{path}` is not what the global skills ask for"),
            fix: "Run `ivar skill sync -g` to put it right".into(),
        }
    }
}

impl Issue {
    pub(super) fn instructions_taken(path: &Utf8Path, source: &Utf8Path) -> Self {
        Self {
            code: "skill.global.instructions_taken",
            subject: path.to_string(),
            what: format!(
                "`{path}` is something ivar did not install, so it stays and this agent does not get the global instructions"
            ),
            fix: format!(
                "To adopt it, copy its text into `{source}`, move or remove it, then run `ivar skill sync -g`"
            ),
        }
    }
    pub(super) fn instructions_unsafe(source: &Utf8Path, why: &str) -> Self {
        Self {
            code: "skill.global.instructions_unsafe",
            subject: source.to_string(),
            what: format!("`{source}` is not linked or sent: {why}"),
            fix: "Make `instructions/` a plain folder with a plain file `AGENTS.md` in it, then run `ivar skill sync -g`".into(),
        }
    }
    pub(super) fn instructions_unchecked(subject: &Utf8Path, why: &str) -> Self {
        Self {
            code: "skill.global.instructions_unchecked",
            subject: subject.to_string(),
            what: format!(
                "the links to the global instructions were not checked and stay as they are, because `{subject}` could not be read: {why}"
            ),
            fix: "Fix what the message names, then run `ivar skill sync -g`".into(),
        }
    }
    pub(super) fn instructions_hidden(path: &Utf8Path, other: &Utf8Path) -> Self {
        Self {
            code: "skill.global.instructions_hidden",
            subject: path.to_string(),
            what: format!(
                "Codex reads `{other}` instead of `{path}`, so it does not get the global instructions"
            ),
            fix: format!("Move or remove `{other}`"),
        }
    }
    pub(super) fn instructions_profile(path: &Utf8Path) -> Self {
        Self {
            code: "skill.global.instructions_profile",
            subject: path.to_string(),
            what: format!(
                "`{path}` belongs to the active harness profile, so this agent keeps it and does not get the global instructions"
            ),
            fix: "To use the global instructions there, undo the profile with `ivar profile rollback`, then run `ivar skill sync -g`".into(),
        }
    }
    pub(super) fn instructions_failed(path: &Utf8Path, error: fs::Error) -> Self {
        Self {
            code: "skill.global.instructions_failed",
            subject: path.to_string(),
            what: format!("could not update `{path}`: {}", Failure::from(error).what),
            fix:
                "Run `ivar skill sync -g` once it can be written, outside a session if one is open"
                    .into(),
        }
    }
}
