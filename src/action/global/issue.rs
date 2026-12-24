//! What could not be done for the global skills, without stopping the rest.

use super::command;
use crate::error::Warning;
use camino::Utf8Path;

/// One thing the links of an agent could not get right.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub code: &'static str,
    /// What it is about: a skill, or a folder.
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
