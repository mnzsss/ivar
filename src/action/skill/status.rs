//! `ivar skill status` — show skill installation state.
//!
//! Reports which skills exist, which are external, and whether their materialised
//! targets diverge from the declaration.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::action::Ctx;
use crate::domain::name::RepoName;
use crate::error::{Outcome, Report, WriteHuman};
#[cfg(test)]
use crate::infra::fs;
use crate::store::skill;

use super::super::discover_hall;

/// One skill's installation status.
#[derive(Debug, Clone, Serialize)]
pub struct SkillStatus {
    /// The skill's id.
    pub id: RepoName,
    /// Whether the skill is authored locally or points to an upstream repo.
    pub source: String,
    /// `false` when `ivar skill disable` turned it off; a disabled skill has
    /// no targets.
    pub enabled: bool,
    /// The categories chosen when an external skill was installed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub categories: Vec<String>,
    /// Material status for each target provider.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub targets: Vec<TargetStatus>,
}

/// Status of one target for a skill.
#[derive(Debug, Clone, Serialize)]
pub struct TargetStatus {
    /// The target identifier (claude / opencode).
    pub target: String,
    /// What exists at the target path right now.
    pub status: String,
}

/// What `ivar skill status` found.
#[derive(Debug, Clone, Serialize)]
pub struct StatusOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// One entry per skill, sorted by id.
    pub skills: Vec<SkillStatus>,
}

impl WriteHuman for StatusOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if self.skills.is_empty() {
            writeln!(w, "No skills in {}.", self.root)?;
            return Ok(());
        }
        writeln!(w, "Skills in {}:", self.root)?;
        for skill in &self.skills {
            let kind = match skill.source.as_str() {
                "authored" => "A",
                "external" => "E",
                _ => "?",
            };
            let state = if skill.enabled { "" } else { " (disabled)" };
            let categories = if skill.categories.is_empty() {
                String::new()
            } else {
                format!(" (categories: {})", skill.categories.join(", "))
            };
            writeln!(w, "  [{kind}] {}{state}{categories}", skill.id)?;
            for target in &skill.targets {
                writeln!(w, "       {}: {}", target.target, target.status)?;
            }
        }
        Ok(())
    }
}

/// Show skill installation state.
pub fn status(ctx: &Ctx) -> Outcome<StatusOutcome> {
    let layout = discover_hall(ctx)?;

    // Both roots. A colliding id is dropped here for the same reason `sync`
    // drops it: neither copy can be materialised, so neither has a status.
    let (skills, _warnings) =
        super::enumerate::enumerate_both(&layout.hall_skills(), &layout.hall_skills_local())?;
    let disabled = skill::read_disabled(layout.root())?;

    // Build status entries.
    let mut skill_statuses = Vec::new();
    for skill in &skills {
        let source_label = match &skill.source {
            crate::domain::skill::Source::Authored => "authored".to_owned(),
            crate::domain::skill::Source::External(_) => "external".to_owned(),
        };

        let categories = match &skill.source {
            crate::domain::skill::Source::External(ext) => ext.categories.clone(),
            crate::domain::skill::Source::Authored => Vec::new(),
        };

        let enabled = !disabled.disabled.contains(skill.id.as_str());
        // A hall skill has no target at the hall root: a session links it into
        // its own view dir, filtered by its profile.
        let targets = Vec::new();

        skill_statuses.push(SkillStatus {
            id: skill.id.clone(),
            source: source_label,
            enabled,
            categories,
            targets,
        });
    }

    skill_statuses.sort_by(|a, b| a.id.cmp(&b.id));

    Ok(Report::new(StatusOutcome {
        root: layout.root().to_path_buf(),
        skills: skill_statuses,
    }))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/skill/status.rs"]
mod tests;
