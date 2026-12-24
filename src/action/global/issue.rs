//! What could not be done for the global skills, without stopping the rest.

use crate::error::Warning;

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
