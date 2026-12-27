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

pub(crate) use apply::verified_projections;
pub(crate) use naming::plan;
pub(crate) use scan::{SOURCE_DIRS, reserved_dirs, reserved_names, scan_repo};

/// Project the skills of the repos in `focus` (`None`: every linked repo) and
/// the hall skills into the session's skills dir: every hall-wide skill, and
/// those scoped to `focus` with `repos:`. `admit` decides, by skill id, which
/// hall skills the session's profile lets through; repo skills keep their
/// per-feature scoping and are not filtered.
///
/// The hall root exposes no hall skill unless `skills.expose_at_root` is on (a
/// harness reads the hall root's skill dirs whatever the profile), so by
/// default this is the only place a hall skill reaches a session, and it is
/// written before the harness launches. With the option on a session still
/// gets its filtered skills here; the root links are unfiltered.
pub(crate) fn materialise(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    view_dir: &Utf8Path,
    home: Option<&Utf8Path>,
    focus: Option<&BTreeSet<String>>,
    admit: &dyn Fn(&str) -> bool,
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
    let hall_skills = session_hall_skills(layout, focus, admit, &mut warnings);
    for skill in &hall_skills {
        reserved.insert(skill.id.as_str().to_owned());
    }
    let mut plan = plan(skills, &reserved);
    for skill in hall_skills {
        plan.add_hall(skill.id.as_str().to_owned(), skill.dir);
    }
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

/// The enabled hall skills a session carries: the hall-wide ones, and those
/// scoped with `repos:` to a repo in `focus` (`None`: all scoped skills), less
/// what `admit` refuses.
fn session_hall_skills(
    layout: &Layout,
    focus: Option<&BTreeSet<String>>,
    admit: &dyn Fn(&str) -> bool,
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
                let in_scope = !s.is_repo_scoped()
                    || focus.is_none_or(|f| s.repos.iter().any(|r| f.contains(r)));
                in_scope && admit(s.id.as_str())
            })
            .collect(),
        Err(failure) => {
            warnings.push(Warning::new(
                "skill.repo_unreadable",
                layout.hall_skills().as_str(),
                format!("hall skills not projected: {failure}"),
            ));
            Vec::new()
        }
    }
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/session/repo_skills.rs"]
mod tests;
