//! Read-only global skill diagnostics.
use super::{Global, Issue, command};
use crate::action::Ctx;
use crate::domain::finding::Finding;
use crate::error::{Outcome, Report, Warning, WriteHuman};
use camino::Utf8PathBuf;
use serde::Serialize;
use std::io;

#[derive(Debug, Clone, Serialize)]
pub struct DoctorOutcome {
    pub root: Utf8PathBuf,
    pub count: u64,
    pub problems: Vec<Finding>,
}
impl WriteHuman for DoctorOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if self.problems.is_empty() {
            return writeln!(w, "No problems found.");
        }
        writeln!(
            w,
            "{} problem{} found:",
            self.problems.len(),
            if self.problems.len() == 1 { "" } else { "s" }
        )?;
        for (i, p) in self.problems.iter().enumerate() {
            writeln!(w, "  {}. {} ({})", i + 1, p.message, p.code)?;
            writeln!(w, "     fix: {}", p.fix.action)?;
        }
        Ok(())
    }
}
pub fn doctor(ctx: &Ctx) -> Outcome<DoctorOutcome> {
    let global = Global::read(ctx)?;
    let skills = global.skills()?;
    let mut problems = Vec::new();
    for (id, reason) in skills.unreadable {
        problems.push(Issue::unreadable(&id, &global.layout.skill(&id), &reason).into());
    }
    let changed = global.changed()?;
    // `plan_agents` reports these below; here they only must not pass for
    // versions that are not on this machine.
    let unread = global.unread()?;
    for (id, dir) in &changed {
        problems.push(Issue::changed(id, dir).into());
    }
    for skill in &skills.skills {
        if let crate::domain::skill::Source::External(source) = &skill.source {
            if source
                .sha
                .as_deref()
                .is_none_or(|sha| !crate::domain::skill::is_commit(sha))
            {
                problems.push(Issue::unpinned(skill.id.as_str(), &source.repo).into());
            } else if !changed.contains_key(skill.id.as_str())
                && !unread.contains_key(skill.id.as_str())
                && global
                    .layout
                    .content(skill)
                    .is_some_and(|dir| !crate::infra::fs::is_dir(&dir).unwrap_or(false))
            {
                problems.push(Issue::not_downloaded(skill.id.as_str()).into());
            }
        }
    }
    let (plans, agent_issues) = global.plan_agents()?;
    problems.extend(
        agent_issues
            .into_iter()
            .filter(|issue| issue.code != "skill.global.changed")
            .map(Into::into),
    );
    for (dir, plan) in plans {
        match plan {
            Ok(plan) => {
                for step in plan.steps {
                    let name = match step {
                        crate::domain::global::LinkStep::Link { name, .. }
                        | crate::domain::global::LinkStep::Unlink { name } => name,
                    };
                    problems.push(Issue::link_stale(&dir.join(name)).into());
                }
            }
            Err(error) => problems.push(super::agents::folder_failed(&dir, error).into()),
        }
    }
    let count = problems.len() as u64;
    Ok(Report::new(DoctorOutcome {
        root: global.layout.root().to_path_buf(),
        count,
        problems,
    }))
}
pub fn problems_beside_hall<'a>(
    ctx: &Ctx,
    hall: impl IntoIterator<Item = &'a str>,
    warnings: &mut Vec<Warning>,
) -> Option<Vec<Finding>> {
    let hall = hall.into_iter().collect::<std::collections::BTreeSet<_>>();
    let mut findings = match doctor(ctx) {
        Ok(report) => report.value.problems,
        Err(failure) if failure.code == "skill.global.no_home" => return None,
        Err(failure) => {
            warnings.push(
                Warning::new(
                    "skill.global.unreadable",
                    "global",
                    format!("the global skills could not be read: {}", failure.what),
                )
                .advisory(),
            );
            return None;
        }
    };
    let global = match Global::read(ctx).and_then(|global| global.view()) {
        Ok(view) => view,
        Err(_) => return Some(findings),
    };
    for skill in global.skills.iter().filter(|skill| {
        skill.enabled
            && skill.state != crate::action::global::State::Unsafe
            && hall.contains(skill.id.as_str())
    }) {
        let id = &skill.id;
        findings.push(Finding::new("skill.duplicate_name", id, format!("`{id}` is a skill of this hall and a global one, and each agent has its own rule for which of the two it uses"), format!("`{}` leaves only the hall's", command("disable", id))));
    }
    Some(findings)
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/doctor.rs"]
mod tests;
