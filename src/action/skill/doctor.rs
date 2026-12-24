//! `ivar skill doctor` — health diagnostics with fix_actions.
//!
//! Scans all declared skills and their materialised targets, reports every
//! problem found, and provides a named fix action for each one.

use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::action::Ctx;
use crate::action::session::repo_skills;
use crate::domain::finding::Finding;
use crate::error::{Outcome, Report, Warning, WriteHuman};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::skill;

use super::super::discover_hall;
use super::root_links::{RootLink, classify_root_link, is_ours, old_copy_message, recorded};

/// What `ivar skill doctor` found.
#[derive(Debug, Clone, Serialize)]
pub struct DoctorOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// Number of problems found.
    pub count: u64,
    /// Every problem with its fix action.
    pub problems: Vec<Finding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub global: Option<Vec<Finding>>,
}

impl WriteHuman for DoctorOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        let global = self.global.as_deref().unwrap_or_default();
        let total = self.problems.len() + global.len();
        if total == 0 {
            writeln!(w, "No problems found.")?;
            return Ok(());
        }
        writeln!(
            w,
            "{} problem{} found:",
            total,
            if total == 1 { "" } else { "s" }
        )?;
        for (i, problem) in self.problems.iter().enumerate() {
            writeln!(w, "  {}. {} ({})", i + 1, problem.message, problem.code)?;
            writeln!(w, "     fix: {}", problem.fix.action)?;
            if let Some(cmd) = &problem.fix.command {
                writeln!(w, "       $ {}", cmd)?;
            }
        }
        for (i, problem) in global.iter().enumerate() {
            let n = self.problems.len() + i + 1;
            writeln!(w, "  {n}. {} ({})", problem.message, problem.code)?;
            writeln!(w, "     fix: {}", problem.fix.action)?;
        }
        Ok(())
    }
}

/// Health diagnostics with fix actions.
pub fn doctor(ctx: &Ctx) -> Outcome<DoctorOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = super::super::read_manifest(&layout)?;

    // Both roots. A collision is a health problem by definition — the id is
    // declared twice and materialises nowhere — so it is reported rather than
    // silently skipped, which is what `doctor` exists for.
    let (skills, collisions) =
        super::enumerate::enumerate_both(&layout.hall_skills(), &layout.hall_skills_local())?;
    let disabled = crate::store::skill::read_disabled(layout.root())?;
    let skills = super::enumerate::enabled(skills, &disabled);
    let unknown_repos = super::enumerate::unknown_repo_warnings(&skills, &manifest);

    // Read each root's state and merge; the diagnostics below reconcile one
    // view of what is declared against one view of what is recorded.
    let mut state = read_state(&layout, crate::domain::skill::SkillRoot::Hall);
    state
        .installations
        .extend(read_state(&layout, crate::domain::skill::SkillRoot::Local).installations);

    let mut problems = collision_problems(collisions);
    for (dir, root) in [
        (layout.hall_skills(), crate::domain::skill::SkillRoot::Hall),
        (
            layout.hall_skills_local(),
            crate::domain::skill::SkillRoot::Local,
        ),
    ] {
        problems.extend(unreadable_problems(super::enumerate::unreadable(
            &dir, root,
        )?));
    }
    problems.extend(unknown_repo_problems(unknown_repos));
    let home = crate::providers::user_home().ok();
    problems.extend(repo_skill_problems(&layout, home.as_deref()));
    let hall_names = skills
        .iter()
        .map(|s| s.id.as_str().to_owned())
        .collect::<Vec<_>>();
    let exposed = exposed_links(&layout, &manifest, skills);
    problems.extend(root_link_problems(&layout, &state, &exposed));
    problems.extend(unmanaged_root_link_problems(&layout, &state, &exposed));
    problems.extend(missing_root_link_problems(&layout, &state, &exposed));
    let mut warnings = Vec::<Warning>::new();
    let global = crate::action::global::problems_beside_hall(
        ctx,
        hall_names.iter().map(String::as_str),
        &mut warnings,
    );
    let count = (problems.len() + global.as_ref().map_or(0, Vec::len)) as u64;
    Ok(Report::with_warnings(
        DoctorOutcome {
            root: layout.root().to_path_buf(),
            count,
            problems,
            global,
        },
        warnings,
    ))
}

// An id declared in both roots materialises nowhere. Report it first: it
// explains why a skill the user can see on disk is absent everywhere else.
fn collision_problems(collisions: Vec<crate::error::Warning>) -> Vec<Finding> {
    let mut problems = Vec::new();
    for collision in collisions {
        problems.push(Finding::new(
            "skill.collision",
            collision.subject.clone(),
            collision.what,
            "Rename one of the two directories so the id is unique.",
        ));
    }
    problems
}

/// A directory in a skills root that every other command passes over, so its
/// skill is missing everywhere without a word.
fn unreadable_problems(broken: Vec<(Utf8PathBuf, String)>) -> Vec<Finding> {
    broken
        .into_iter()
        .map(|(dir, reason)| {
            Finding::new(
                "skill.unreadable",
                dir.file_name().unwrap_or_default(),
                format!("`{dir}` cannot be used as a skill: {reason}"),
                "Fix its SKILL.md, or delete the directory.",
            )
        })
        .collect()
}

fn unknown_repo_problems(warnings: Vec<crate::error::Warning>) -> Vec<Finding> {
    warnings
        .into_iter()
        .map(|w| {
            Finding::new(
                w.code,
                w.subject,
                w.what,
                "Fix the `repos:` field of the skill, or add the repo to ivar.json.",
            )
        })
        .collect()
}

fn repo_skill_problems(layout: &Layout, home: Option<&Utf8Path>) -> Vec<Finding> {
    let Ok(Some(manifest)) = Manifest::read(layout) else {
        return Vec::new();
    };
    let mut skills = Vec::new();
    for repo in manifest.repos() {
        let worktree = layout.repo_worktree(repo.name(), repo.default_branch());
        skills.extend(repo_skills::scan_repo(repo.name().as_str(), &worktree).skills);
    }
    let mut reserved =
        repo_skills::reserved_names(&repo_skills::reserved_dirs(layout.root(), home));
    // A session carries the hall's own skills beside the repo's, so a repo
    // skill of the same name is renamed there, whatever the hall root holds.
    if let Ok((hall_skills, _)) =
        super::enumerate::enumerate_both(&layout.hall_skills(), &layout.hall_skills_local())
        && let Ok(disabled) = crate::store::skill::read_disabled(layout.root())
    {
        reserved.extend(
            super::enumerate::enabled(hall_skills, &disabled)
                .into_iter()
                .map(|skill| skill.id.as_str().to_owned()),
        );
    }
    repo_skills::plan(skills, &reserved)
        .warnings
        .into_iter()
        .map(|w| {
            let fix = if w.code == "skill.repo_prefixed" {
                "Both skills work. Renaming one is optional, only to drop the prefix."
            } else {
                "Rename the repo skill or the hall/user skill so each name is unique."
            };
            Finding::new(w.code, w.subject, w.what, fix)
        })
        .collect()
}

/// A link ivar recorded at the hall root for a hall skill, still on disk. A
/// harness reads the root's skill dirs whatever a session's profile says, so
/// hall skills are delivered in the session's view dir instead and `ivar skill
/// sync` removes what an earlier ivar left at the root. A path that is no
/// longer what ivar made is not reported: sync leaves it alone. A copy counts.
fn root_link_problems(
    layout: &Layout,
    state: &crate::domain::skill_sync::State,
    exposed: &[ExposedLink],
) -> Vec<Finding> {
    let mut problems = Vec::new();
    for (id, entry) in &state.installations {
        for (target_id, provider) in &entry.providers {
            // With `skills.expose_at_root` on, the link of a declared, enabled
            // skill is what the hall asks for, not stale.
            if exposed
                .iter()
                .any(|link| link.skill.id.as_str() == id && link.target == *target_id)
            {
                continue;
            }
            let path = layout.root().join(&provider.target_path);
            // The same test sync applies before it removes a recorded path. One
            // that is gone passes it too, which only clears its record.
            let mode = provider.mode.unwrap_or_default();
            let gone = matches!(
                fs::read_symlink(&path),
                Ok(fs::SymlinkTarget::Absent) | Err(_)
            );
            if gone || !is_ours(&path, &entry.source_path, mode) {
                continue;
            }
            problems.push(
                Finding::new(
                    "skill.root_link_stale",
                    format!("{id}@{}", target_id.as_str()),
                    format!(
                        "`{id}` is still linked at `{path}`; hall skills are delivered in a session's view dir, so the hall root exposes them whatever the profile"
                    ),
                    "Run `ivar skill sync` to remove it.",
                )
                .with_command("ivar skill sync"),
            );
        }
    }
    problems.sort_by(|a, b| a.subject.cmp(&b.subject));
    problems
}

/// A symlink in a hall-root skill dir that points into `.ivar/skills` or
/// `.ivar/skills-local` and that ivar did not record. A harness reads the root's
/// skill dirs whatever the session's profile says, so such a link exposes the
/// skill to every profile. Diagnostic only: the link is the user's.
fn unmanaged_root_link_problems(
    layout: &Layout,
    state: &crate::domain::skill_sync::State,
    exposed: &[ExposedLink],
) -> Vec<Finding> {
    // Recorded links are compared by their canonical parent dir plus name, so
    // a hall root reached through a symlinked path still matches.
    let anchor = |path: &Utf8Path| -> Option<Utf8PathBuf> {
        Some(
            fs::canonicalize(path.parent()?)
                .ok()?
                .join(path.file_name()?),
        )
    };
    let recorded: std::collections::BTreeSet<Utf8PathBuf> = state
        .installations
        .values()
        .flat_map(|entry| entry.providers.values())
        .filter_map(|provider| anchor(&layout.root().join(&provider.target_path)))
        .collect();
    let roots: Vec<Utf8PathBuf> = [layout.hall_skills(), layout.hall_skills_local()]
        .iter()
        .filter_map(|dir| fs::canonicalize(dir).ok())
        .collect();
    let mut problems = Vec::new();
    for dir in repo_skills::reserved_dirs(layout.root(), None) {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            if anchor(&entry).is_some_and(|entry| recorded.contains(&entry)) {
                continue;
            }
            if !matches!(fs::read_symlink(&entry), Ok(fs::SymlinkTarget::Target(_))) {
                continue;
            }
            // What `ivar skill sync` would adopt is not a stray link.
            if exposed.iter().any(|link| {
                link.path == entry
                    && classify_root_link(&link.path, &link.skill, None) == RootLink::Adoptable
            }) {
                continue;
            }
            let Ok(resolved) = fs::canonicalize(&entry) else {
                continue;
            };
            if !roots.iter().any(|root| resolved.starts_with(root)) {
                continue;
            }
            let name = entry.file_name().unwrap_or_default();
            problems.push(Finding::new(
                "skill.root_link_unmanaged",
                entry.to_string(),
                format!(
                    "`{entry}` links `{name}` at the hall root and ivar did not record it; a harness reads the root's skill dirs whatever the session's profile says, so this exposes the skill to every profile"
                ),
                "Remove the link; the skill reaches a session through its view dir.",
            ));
        }
    }
    problems.sort_by(|a, b| a.subject.cmp(&b.subject));
    problems
}

/// One link `skills.expose_at_root` asks for: an enabled, hall-wide skill at
/// the root skill dir of a provider that has one.
struct ExposedLink {
    skill: crate::domain::skill::Skill,
    target: crate::domain::skill_sync::TargetId,
    path: Utf8PathBuf,
}

/// Every link the hall asks for. Empty while the option is off.
fn exposed_links(
    layout: &Layout,
    manifest: &Manifest,
    skills: Vec<crate::domain::skill::Skill>,
) -> Vec<ExposedLink> {
    if !manifest.expose_skills_at_root() {
        return Vec::new();
    }
    let targets = super::root_links::exposed_targets(&super::available_targets(manifest));
    let mut links = Vec::new();
    for skill in super::root_links::exposed_skills(skills) {
        for &target in &targets {
            let path = layout
                .root()
                .join(skill::target_path(target, skill.id.as_str()));
            links.push(ExposedLink {
                skill: skill.clone(),
                target,
                path,
            });
        }
    }
    links
}

/// An enabled skill the hall exposes at the root whose link is not there, or
/// where a copy an earlier ivar made shows an old version of the skill.
/// A path holding something ivar did not create is a conflict `ivar skill
/// sync` reports as it runs, not a missing link.
fn missing_root_link_problems(
    layout: &Layout,
    state: &crate::domain::skill_sync::State,
    exposed: &[ExposedLink],
) -> Vec<Finding> {
    let mut problems = Vec::new();
    for link in exposed {
        let id = &link.skill.id;
        let subject = format!("{id}@{}", link.target.as_str());
        let recorded = recorded(state, id.as_str(), link.target);
        match classify_root_link(&link.path, &link.skill, recorded) {
            RootLink::Missing | RootLink::Broken => problems.push(
                Finding::new(
                    "skill.root_link_missing",
                    subject,
                    format!(
                        "`{id}` is not linked at `{}`, but `skills.expose_at_root` is on",
                        link.path.strip_prefix(layout.root()).unwrap_or(&link.path)
                    ),
                    "Run `ivar skill sync` to create it.",
                )
                .with_command("ivar skill sync"),
            ),
            RootLink::OldCopy => problems.push(Finding::new(
                "skill.root_copy_outdated",
                subject,
                old_copy_message(&link.path, &link.skill),
                format!(
                    "Delete `{}`, then run `ivar skill sync` to link the skill there.",
                    link.path
                ),
            )),
            RootLink::Linked | RootLink::Adoptable | RootLink::Copied | RootLink::Conflict => {}
        }
    }
    problems.sort_by(|a, b| a.subject.cmp(&b.subject));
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
