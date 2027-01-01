//! Read-only global skill diagnostics.
use super::downloads::Scan;
use super::{Global, Issue, command};
use crate::action::Ctx;
use crate::domain::finding::Finding;
use crate::error::{Outcome, Report, Warning, WriteHuman};
use crate::store::global::GlobalSkills;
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
    let scan = global.scan(&skills)?;
    let mut warnings = Vec::new();
    let outcome = examine(&global, &skills, &scan, &mut warnings);
    Ok(Report::with_warnings(outcome, warnings))
}

fn examine(
    global: &Global,
    skills: &GlobalSkills,
    scan: &Scan,
    warnings: &mut Vec<Warning>,
) -> DoctorOutcome {
    let mut problems = Vec::new();
    for (id, reason) in &skills.unreadable {
        problems.push(Issue::unreadable(id, &global.layout.skill(id), reason).into());
    }
    let changed = scan.changed(skills);
    for (id, dir) in &changed {
        problems.push(Issue::changed(id, dir).into());
    }
    problems.extend(
        skills
            .skills
            .iter()
            .filter_map(|skill| scan.missing(skill, &changed))
            .map(Into::into),
    );
    let (plans, agent_issues) = global.plan_for(skills, scan);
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
    add_instructions(global, &mut problems);
    add_sync_obstacles(global, &mut problems, warnings);
    let count = problems.len() as u64;
    DoctorOutcome {
        root: global.layout.root().to_path_buf(),
        count,
        problems,
    }
}
/// Add what is wrong with the links to the global instructions.
fn add_instructions(global: &Global, problems: &mut Vec<Finding>) {
    let (plans, issues) = global.plan_instructions();
    problems.extend(issues.into_iter().map(Into::into));
    for (place, plan) in plans {
        match plan {
            Ok(plan) if plan.steps.is_empty() => {}
            Ok(_) => problems.push(Issue::link_stale(&place.path()).into()),
            Err(error) => problems.push(Issue::instructions_failed(&place.path(), error).into()),
        }
    }
}
/// Add what the next sync would refuse. A git that cannot answer costs only
/// this part of the diagnosis, so it is a warning beside the rest.
fn add_sync_obstacles(global: &Global, problems: &mut Vec<Finding>, warnings: &mut Vec<Warning>) {
    let mut refusals = Vec::new();
    if let Err(failure) = global.sync_obstacles(&mut refusals) {
        warnings.push(
            Warning::new(
                "skill.global.unreadable",
                "global",
                format!(
                    "what would stop the next sync could not be checked: {}",
                    failure.what
                ),
            )
            .advisory(),
        );
    }
    problems.extend(refusals.into_iter().map(|refusal| {
        let fix = refusal
            .fix_actions
            .into_iter()
            .next()
            .map(|action| action.what)
            .unwrap_or_default();
        Finding::new(refusal.code, "skills", refusal.what, fix)
    }));
}
pub fn problems_beside_hall<'a>(
    ctx: &Ctx,
    hall: impl IntoIterator<Item = &'a str>,
    warnings: &mut Vec<Warning>,
) -> Option<Vec<Finding>> {
    let hall = hall.into_iter().collect::<std::collections::BTreeSet<_>>();
    let read = Global::read(ctx).and_then(|global| {
        let skills = global.skills()?;
        let scan = global.scan(&skills)?;
        Ok((global, skills, scan))
    });
    let (global, skills, scan) = match read {
        Ok(read) => read,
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
    let mut findings = examine(&global, &skills, &scan, warnings).problems;
    let (view, _) = global.view_of(&skills, &scan);
    for skill in view.skills.iter().filter(|skill| {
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
