//! Repo skills in session view dirs: find the skills a hall repo ships in
//! its provider skill dirs, decide the name each one gets in a session so a
//! hall or user skill is never shadowed, and project them into the session's
//! skills dir.

mod apply;
mod naming;
mod scan;
mod skill_md;

use std::collections::BTreeSet;

use camino::Utf8Path;

use crate::domain::provider::Provider;
use crate::domain::skill::Skill;
use crate::error::{Failure, Warning};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

pub(crate) use naming::plan;
pub(crate) use scan::{reserved_dirs, reserved_names, scan_repo};

/// Project the skills of the repos in `focus` (`None`: every linked repo) and
/// the hall skills scoped to them with `repos:` into the session's skills dir.
pub(crate) fn materialise(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    view_dir: &Utf8Path,
    home: Option<&Utf8Path>,
    focus: Option<&BTreeSet<String>>,
) -> Result<Vec<Warning>, Failure> {
    let mut warnings = Vec::new();
    let mut skills = Vec::new();
    for repo in manifest.repos() {
        if focus.is_some_and(|f| !f.contains(repo.name().as_str())) {
            continue;
        }
        let linked = view_dir.join(repo.name().as_str());
        // Only repos `view::materialise` actually linked (a missing worktree is skipped there).
        if !matches!(fs::read_symlink(&linked)?, fs::SymlinkTarget::Target(_)) {
            continue;
        }
        let scan = scan_repo(repo.name().as_str(), &linked);
        warnings.extend(scan.warnings);
        skills.extend(scan.skills);
    }
    let mut reserved = reserved_names(&reserved_dirs(layout.root(), home));
    let hall_skills = scoped_hall_skills(layout, focus, &mut warnings);
    for skill in &hall_skills {
        reserved.insert(skill.id.as_str().to_owned());
    }
    let mut plan = plan(skills, &reserved);
    for skill in hall_skills {
        let name = skill.id.as_str().to_owned();
        plan.entries.push(naming::Planned {
            skill: scan::RepoSkill {
                repo: "hall".to_owned(),
                name: name.clone(),
                source_rel: skill.dir.clone(),
                hall_dir: Some(skill.dir),
            },
            dest_name: name,
            placement: naming::Placement::Bare,
        });
    }
    plan.entries.sort_by(|a, b| a.dest_name.cmp(&b.dest_name));
    warnings.extend(
        plan.warnings
            .iter()
            .filter(|w| w.code != "skill.repo_prefixed")
            .cloned(),
    );
    warnings.extend(apply::apply(
        view_dir,
        &view_dir.join(provider.skills_dir()),
        &plan,
    )?);
    Ok(warnings)
}

/// The enabled hall skills scoped with `repos:` to a repo in `focus`
/// (`None`: all scoped skills).
fn scoped_hall_skills(
    layout: &Layout,
    focus: Option<&BTreeSet<String>>,
    warnings: &mut Vec<Warning>,
) -> Vec<Skill> {
    let found = crate::action::skill::enumerate::enumerate_both(
        &layout.hall_skills(),
        &layout.hall_skills_local(),
    )
    .and_then(|(skills, _)| {
        let disabled = crate::store::skill::read_disabled(layout.root())?;
        Ok(crate::action::skill::enumerate::enabled(skills, &disabled))
    });
    match found {
        Ok(skills) => skills
            .into_iter()
            .filter(|s| {
                s.is_repo_scoped() && focus.is_none_or(|f| s.repos.iter().any(|r| f.contains(r)))
            })
            .collect(),
        Err(failure) => {
            warnings.push(Warning::new(
                "skill.repo_unreadable",
                layout.hall_skills().as_str(),
                format!("repo-scoped hall skills not projected: {failure}"),
            ));
            Vec::new()
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/session/repo_skills.rs"]
mod tests;
