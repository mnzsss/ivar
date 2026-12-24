//! Update pinned global skills.

use crate::action::skill::add::discover_candidates;
use crate::action::skill::install::valid_id;
use crate::action::skill::update::UpdateInput;
use crate::domain::skill::Source;
use crate::error::{Outcome, Warning};
use std::collections::{BTreeMap, BTreeSet};

use super::change::{Change, Done, GlobalChange};
use super::downloads::GitHub;
use super::{Ctx, Global};

pub fn update(ctx: &Ctx, input: &UpdateInput) -> Outcome<GlobalChange> {
    let mut global = Global::write(ctx)?;
    let skills = global.skills()?;
    let mut selected = if input.skills.is_empty() {
        skills
            .skills
            .iter()
            .filter(|s| matches!(s.source, Source::External(_)))
            .map(|s| s.id.to_string())
            .collect::<Vec<_>>()
    } else {
        input.skills.clone()
    };
    selected.sort();
    selected.dedup();
    let mut done = Done::default();
    let mut github = GitHub::default();
    let scan = global.scan(&skills)?;
    let changed = scan.changed(&skills);
    let mut targets = Vec::new();
    let mut moved = BTreeMap::<(String, String), (String, BTreeSet<String>)>::new();
    for id in selected {
        let Some(skill) = skills.get(&id) else {
            if let Some(dir) = changed.get(&id) {
                done.warnings
                    .push(super::issue::Issue::changed(&id, dir).into());
            } else if let Some((_, reason)) = skills.unreadable.iter().find(|(name, _)| name == &id)
            {
                done.warnings.push(Warning::new(
                    "skill.update.parse_error",
                    &id,
                    format!("could not read it: {reason}"),
                ));
            } else if let Some(failure) = scan.unread.get(&id) {
                done.warnings.push(download_warning(&id, &failure.what));
            } else {
                done.warnings.push(Warning::new(
                    "skill.update.not_found",
                    &id,
                    "no global skill has this name; `ivar skill list -g` shows the names",
                ));
            }
            continue;
        };
        let Source::External(source) = &skill.source else {
            if !input.skills.is_empty() {
                done.warnings.push(Warning::new(
                    "skill.update.authored_noop",
                    &id,
                    "authored skill — update is a no-op",
                ));
            }
            continue;
        };
        if let Some(dir) = changed.get(&id) {
            done.warnings
                .push(super::issue::Issue::changed(&id, dir).into());
            continue;
        }
        // Changes in a folder that cannot be read would not be seen above.
        if let Some(failure) = scan.unread.get(&id) {
            done.warnings.push(download_warning(&id, &failure.what));
            continue;
        }
        targets.push((id, source.clone()));
    }
    for (id, source) in targets {
        match global.follow(ctx, &mut github, &id, &source) {
            Ok(Some(next)) => match global.repin(&id, &next) {
                Ok(()) => {
                    done.changed.push(id.clone());
                    if !next.categories.is_empty() {
                        let group = moved
                            .entry((next.repo.clone(), next.git_ref.clone()))
                            .or_insert_with(|| {
                                (next.sha.clone().unwrap_or_default(), BTreeSet::new())
                            });
                        group.1.extend(next.categories.iter().cloned());
                    }
                }
                Err(e) => done.warnings.push(download_warning(&id, &e.what)),
            },
            Ok(None) => done.unchanged.push(id),
            Err(e) => done.warnings.push(download_warning(&id, &e.what)),
        }
    }
    install_categories(ctx, &mut global, &mut github, moved, &mut done);
    global.finish(Change::Updated, done)
}

fn install_categories(
    ctx: &Ctx,
    global: &mut Global,
    github: &mut GitHub,
    moved: BTreeMap<(String, String), (String, BTreeSet<String>)>,
    done: &mut Done,
) {
    for ((repo, reference), (commit, categories)) in moved {
        let found = github
            .downloads
            .get(ctx, &repo, &commit)
            .and_then(|root| discover_candidates(root, &repo));
        let mut candidates = match found {
            Ok(candidates) => candidates,
            Err(error) => {
                done.warnings.push(category_warning(&repo, &error.what));
                continue;
            }
        };
        candidates.sort_by(|a, b| a.path.cmp(&b.path));
        for candidate in candidates.into_iter().filter(|candidate| {
            candidate
                .categories
                .iter()
                .any(|category| categories.contains(category))
        }) {
            let valid = match valid_id(&candidate.id) {
                Ok(id) => id,
                Err(error) => {
                    done.warnings
                        .push(category_warning(&candidate.id, &error.what));
                    continue;
                }
            };
            match global.taken(valid.as_str()) {
                Ok(true) => continue,
                Err(error) => {
                    done.warnings
                        .push(category_warning(&candidate.id, &error.what));
                    continue;
                }
                Ok(false) => {}
            }
            let source = crate::domain::skill::ExternalRef {
                repo: repo.clone(),
                path: if candidate.path.is_empty() {
                    ".".to_owned()
                } else {
                    candidate.path.clone()
                },
                git_ref: reference.clone(),
                sha: Some(commit.clone()),
                categories: categories.iter().cloned().collect(),
            };
            let result = global
                .download(ctx, &mut github.downloads, valid.as_str(), &source, &commit)
                .and_then(|()| global.forget_disabled(&[valid.to_string()]))
                .and_then(|()| global.write_pointer(valid.as_str(), &source));
            match result {
                Ok(()) => done.added.push(valid.to_string()),
                Err(error) => done
                    .warnings
                    .push(category_warning(&valid.to_string(), &error.what)),
            }
        }
    }
}

fn download_warning(id: &str, cause: &str) -> Warning {
    Warning::new(
        "skill.update.download_failed",
        id,
        format!("could not update: {cause}"),
    )
}

fn category_warning(id: &str, cause: &str) -> Warning {
    Warning::new(
        "skill.update.categories_failed",
        id,
        format!("could not add the new skills of the chosen categories: {cause}"),
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/update.rs"]
mod tests;
