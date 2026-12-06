//! `ivar skill doctor` — health diagnostics with fix_actions.
//!
//! Scans all declared skills and their materialised targets, reports every
//! problem found, and provides a named fix action for each one.

use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::action::Ctx;
use crate::action::session::repo_skills;
use crate::domain::skill_sync::{MaterialStatus, Target, TargetId};
use crate::error::{FixAction, Outcome, Report, WriteHuman};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::render;
use crate::store::skill;

use super::super::discover_hall;

/// One problem found by the doctor.
#[derive(Debug, Clone, Serialize)]
pub struct Problem {
    /// Stable identifier for this kind of problem.
    pub code: &'static str,
    /// What the problem is about (skill id).
    pub subject: String,
    /// Human-readable description.
    pub what: String,
    /// A named fix the user can run.
    pub fix_action: FixAction,
}

/// What `ivar skill doctor` found.
#[derive(Debug, Clone, Serialize)]
pub struct DoctorOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// Number of problems found.
    pub count: u64,
    /// Every problem with its fix action.
    pub problems: Vec<Problem>,
}

impl WriteHuman for DoctorOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if self.problems.is_empty() {
            writeln!(w, "No problems found.")?;
            return Ok(());
        }
        writeln!(
            w,
            "{} problem{} found:",
            self.problems.len(),
            if self.problems.len() == 1 { "" } else { "s" }
        )?;
        for (i, problem) in self.problems.iter().enumerate() {
            writeln!(w, "  {}. {} ({})", i + 1, problem.what, problem.code)?;
            writeln!(w, "     fix: {}", problem.fix_action.what)?;
            if let Some(cmd) = &problem.fix_action.command {
                writeln!(w, "       $ {}", cmd)?;
            }
        }
        Ok(())
    }
}

/// Health diagnostics with fix actions.
pub fn doctor(ctx: &Ctx) -> Outcome<DoctorOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = super::super::read_manifest(&layout)?;
    let available = super::available_targets(&manifest);

    // Both roots. A collision is a health problem by definition — the id is
    // declared twice and materialises nowhere — so it is reported rather than
    // silently skipped, which is what `doctor` exists for.
    let (skills, collisions) =
        super::enumerate::enumerate_both(&layout.hall_skills(), &layout.hall_skills_local())?;
    let disabled = crate::store::skill::read_disabled(layout.root())?;
    let skills = super::enumerate::enabled(skills, &disabled);
    let unknown_repos = super::enumerate::unknown_repo_warnings(&skills, &manifest);
    let skills = super::enumerate::hall_wide(skills);

    // Read each root's state and merge; the diagnostics below reconcile one
    // view of what is declared against one view of what is recorded.
    let mut state = read_state(&layout, crate::domain::skill::SkillRoot::Hall);
    state
        .installations
        .extend(read_state(&layout, crate::domain::skill::SkillRoot::Local).installations);

    let targets = build_doctor_targets(&skills, &layout, &available);

    let mut problems = collision_problems(collisions);
    problems.extend(unknown_repo_problems(unknown_repos));
    let home = crate::providers::user_home().ok();
    problems.extend(repo_skill_problems(&layout, home.as_deref()));
    problems.extend(target_status_problems(&skills, &targets, &available));
    problems.extend(orphaned_target_problems(
        &layout, &skills, &state, &available,
    ));
    problems.extend(orphaned_state_problems(&skills, &state));
    let count = problems.len() as u64;

    Ok(Report::new(DoctorOutcome {
        root: layout.root().to_path_buf(),
        count,
        problems,
    }))
}

fn build_doctor_targets(
    skills: &[crate::domain::skill::Skill],
    layout: &crate::store::layout::Layout,
    available: &[TargetId],
) -> Vec<Target> {
    let mut targets = Vec::new();
    for skill in skills {
        for &target_id in available {
            // `target_path` is hall-relative; join onto the hall root and
            // verify the whole-directory link the renderer actually creates.
            let path = layout
                .root()
                .join(skill::target_path(target_id, skill.id.as_str()));
            let status = render::verify_status(&path, &skill.dir, skill.render_mode());
            targets.push(Target {
                id: target_id,
                skill: skill.id.clone(),
                path,
                source_path: skill.dir.clone(),
                source_hash: String::new(), // Not needed for diagnosis.
                status,
            });
        }
    }
    targets
}

// An id declared in both roots materialises nowhere. Report it first: it
// explains why a skill the user can see on disk is absent everywhere else.
fn collision_problems(collisions: Vec<crate::error::Warning>) -> Vec<Problem> {
    let mut problems = Vec::new();
    for collision in collisions {
        problems.push(Problem {
            code: "skill.collision",
            subject: collision.subject.clone(),
            what: collision.what,
            fix_action: FixAction::unsafe_(
                "skill.rename_one",
                "Rename one of the two directories so the id is unique.",
            ),
        });
    }
    problems
}

fn unknown_repo_problems(warnings: Vec<crate::error::Warning>) -> Vec<Problem> {
    warnings
        .into_iter()
        .map(|w| Problem {
            code: w.code,
            subject: w.subject,
            what: w.what,
            fix_action: FixAction::unsafe_(
                "skill.fix_repos",
                "Fix the `repos:` field of the skill, or add the repo to ivar.json.",
            ),
        })
        .collect()
}

fn repo_skill_problems(layout: &Layout, home: Option<&Utf8Path>) -> Vec<Problem> {
    let Ok(Some(manifest)) = Manifest::read(layout) else {
        return Vec::new();
    };
    let mut skills = Vec::new();
    for repo in manifest.repos() {
        let worktree = layout.repo_worktree(repo.name(), repo.default_branch());
        skills.extend(repo_skills::scan_repo(repo.name().as_str(), &worktree).skills);
    }
    let reserved = repo_skills::reserved_names(&repo_skills::reserved_dirs(layout.root(), home));
    repo_skills::plan(skills, &reserved)
        .warnings
        .into_iter()
        .map(|w| Problem {
            code: w.code,
            subject: w.subject,
            what: w.what,
            fix_action: FixAction::unsafe_(
                "skill.rename_repo_skill",
                "Rename the repo skill or the hall/user skill so each name is unique.",
            ),
        })
        .collect()
}

fn target_status_problems(
    skills: &[crate::domain::skill::Skill],
    targets: &[Target],
    available: &[TargetId],
) -> Vec<Problem> {
    let mut problems = Vec::new();
    for skill in skills {
        // Check each target.
        for &target_id in available {
            let target = targets
                .iter()
                .find(|t| t.skill == skill.id && t.id == target_id);
            if let Some(t) = target {
                match &t.status {
                    MaterialStatus::Missing => {
                        problems.push(Problem {
                            code: "skill.target_missing",
                            subject: format!("{}@{}", skill.id, target_id.as_str()),
                            what: format!(
                                "materialised target for `{}` at `{}` is missing",
                                skill.id, t.path
                            ),
                            fix_action: FixAction::safe(
                                "skill.sync",
                                "Run `ivar skill sync` to repair.",
                            )
                            .command("ivar skill sync"),
                        });
                    }
                    MaterialStatus::WrongLink => {
                        problems.push(Problem {
                            code: "skill.wrong_link",
                            subject: format!("{}@{}", skill.id, target_id.as_str()),
                            what: format!("symlink for `{}` points to the wrong target", skill.id),
                            fix_action: FixAction::safe(
                                "skill.sync",
                                "Run `ivar skill sync` to update the link.",
                            )
                            .command("ivar skill sync"),
                        });
                    }
                    MaterialStatus::NotLink => {
                        problems.push(Problem {
                            code: "skill.not_a_symlink",
                            subject: format!("{}@{}", skill.id, target_id.as_str()),
                            what: format!("target for `{}` exists but is not a symlink", skill.id),
                            fix_action: FixAction::safe(
                                "skill.sync",
                                "Run `ivar skill sync` to replace with a symlink.",
                            )
                            .command("ivar skill sync"),
                        });
                    }
                    MaterialStatus::BrokenSymlink => {
                        problems.push(Problem {
                            code: "skill.broken_symlink",
                            subject: format!("{}@{}", skill.id, target_id.as_str()),
                            what: format!(
                                "symlink for `{}` points to a non-existent target",
                                skill.id
                            ),
                            fix_action: FixAction::safe(
                                "skill.sync",
                                "Run `ivar skill sync` to repair the broken link.",
                            )
                            .command("ivar skill sync"),
                        });
                    }
                    MaterialStatus::Ok => {}
                }
            }
        }
    }
    problems
}

/// A declared skill's recorded target for a provider the hall no longer
/// lists, still on disk. Undeclared skills are `skill.orphaned_state`.
fn orphaned_target_problems(
    layout: &Layout,
    skills: &[crate::domain::skill::Skill],
    state: &crate::domain::skill_sync::State,
    available: &[TargetId],
) -> Vec<Problem> {
    let mut problems = Vec::new();
    for skill in skills {
        let Some(entry) = state.installations.get(skill.id.as_str()) else {
            continue;
        };
        for (target_id, provider) in &entry.providers {
            let path = layout.root().join(&provider.target_path);
            if available.contains(target_id) || !fs::exists(&path).unwrap_or(false) {
                continue;
            }
            problems.push(Problem {
                code: "skill.target_orphaned",
                subject: format!("{}@{}", skill.id, target_id.as_str()),
                what: format!(
                    "`{}` is materialised at `{path}` for a provider the hall no longer lists",
                    skill.id
                ),
                fix_action: FixAction::safe("skill.sync", "Run `ivar skill sync` to remove it.")
                    .command("ivar skill sync"),
            });
        }
    }
    problems.sort_by(|a, b| a.subject.cmp(&b.subject));
    problems
}

fn orphaned_state_problems(
    skills: &[crate::domain::skill::Skill],
    state: &crate::domain::skill_sync::State,
) -> Vec<Problem> {
    let mut problems = Vec::new();
    let declared: std::collections::HashSet<&str> = skills.iter().map(|s| s.id.as_str()).collect();
    for (id, entry) in &state.installations {
        if !declared.contains(id.as_str()) {
            for _provider in entry.providers.values() {
                problems.push(Problem {
                    code: "skill.orphaned_state",
                    subject: id.clone(),
                    what: format!(
                        "installation state references skill `{id}` which no longer exists",
                    ),
                    fix_action: FixAction::safe(
                        "skill.sync",
                        "Run `ivar skill sync` to clean up orphaned state.",
                    )
                    .command("ivar skill sync"),
                });
            }
        }
    }
    problems
}

/// Read one root's recorded state, treating an unreadable file as empty.
fn read_state(
    layout: &crate::store::layout::Layout,
    root: crate::domain::skill::SkillRoot,
) -> crate::domain::skill_sync::State {
    skill::read(layout.root(), root)
        .unwrap_or_default()
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "../../../tests/unit/action/skill/doctor.rs"]
mod tests;
