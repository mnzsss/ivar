use std::collections::BTreeSet;

use camino::Utf8Path;

use super::{Candidate, Roots, SuggestReport, TaskPath, file_text, task_sources};
use crate::domain::feature::Feature;
use crate::domain::name::RepoName;

pub(super) fn resolve(
    report: &mut SuggestReport,
    feature: &Feature,
    roots: &Roots,
    declared: &[RepoName],
    paths: impl Iterator<Item = String>,
) -> Vec<TaskPath> {
    let mut out = Vec::new();
    let pool: Vec<_> = roots
        .keys()
        .filter(|repo| {
            declared.is_empty()
                || declared.iter().any(|name| name.as_str() == repo.as_str())
                || feature
                    .promotions
                    .keys()
                    .any(|name| name.as_str() == repo.as_str())
        })
        .collect();
    let promoted = feature
        .promotions
        .keys()
        .next()
        .filter(|_| feature.promotions.len() == 1)
        .and_then(|name| roots.get_key_value(name.as_str()))
        .map(|(name, _)| name);
    for raw in paths.collect::<BTreeSet<_>>() {
        let (qualifier, path) = raw
            .split_once(':')
            .map_or((None, raw.as_str()), |(repo, path)| (Some(repo), path));
        if !task_sources::relative(path) {
            report.note(
                report.task.clone(),
                "excluded",
                format!("Invalid task path {raw}"),
            );
            continue;
        }
        let repos = match qualifier {
            Some(repo) => roots
                .get_key_value(repo)
                .map(|(name, _)| name)
                .into_iter()
                .collect(),
            None => closest(roots, &pool, path, promoted),
        };
        if repos.is_empty() {
            report.note(
                report.task.clone(),
                "unavailable",
                format!("No checkout resolves {raw}"),
            );
        }
        let ambiguous = repos.len() > 1;
        for repo in repos {
            out.push(TaskPath {
                repo: repo.clone(),
                path: path.to_owned(),
                ambiguous,
            });
        }
    }
    if out.is_empty() {
        report.note(
            report.task.clone(),
            "unavailable",
            "No task paths were resolved from the packet's Files section",
        );
    }
    out
}

fn closest<'a>(
    roots: &Roots,
    pool: &[&'a String],
    path: &str,
    promoted: Option<&'a String>,
) -> Vec<&'a String> {
    for ancestor in Utf8Path::new(path).ancestors() {
        // Reaching the checkout root means no path or parent directory matched.
        if ancestor.as_str().is_empty()
            && let Some(repo) = promoted
        {
            return vec![repo];
        }
        let found: Vec<_> = pool
            .iter()
            .copied()
            .filter(|repo| {
                let Some(root) = roots.get(*repo) else {
                    return false;
                };
                if ancestor.as_str().is_empty() {
                    return root.is_dir();
                }
                task_sources::confined(root, ancestor.as_str())
                    .is_some_and(|found| ancestor.as_str() == path || found.is_dir())
            })
            .collect();
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

pub(super) fn instructions(report: &mut SuggestReport, roots: &Roots, paths: &[TaskPath]) {
    for task in paths {
        let Some(root) = roots.get(&task.repo) else {
            continue;
        };
        if !root.is_dir() {
            report.note(&task.repo, "unavailable", "Repository checkout is missing");
            continue;
        }
        let path = Utf8Path::new(&task.path);
        let dir = if root.join(path).is_dir() {
            Some(path)
        } else {
            path.parent()
        };
        for dir in dir.into_iter().flat_map(Utf8Path::ancestors) {
            for name in ["AGENTS.md", "CLAUDE.md"] {
                let rel = dir.join(name);
                let origin = format!("{}/{}", task.repo, rel);
                let Some(file) =
                    task_sources::confined(root, rel.as_str()).filter(|file| file.is_file())
                else {
                    if root.join(&rel).symlink_metadata().is_ok() {
                        report.note(
                            &origin,
                            "unavailable",
                            "Instruction could not be resolved inside the checkout",
                        );
                    }
                    continue;
                };
                let text = file_text(&file);
                let reason = if task.ambiguous {
                    format!(
                        "May govern {}; qualify the path as {}:{}",
                        task.path, task.repo, task.path
                    )
                } else {
                    format!("Governs {}:{}", task.repo, task.path)
                };
                let mut candidate = Candidate::new(
                    format!("instruction:{origin}"),
                    origin.clone(),
                    format!("repo:{}/{}", task.repo, dir),
                    reason,
                    true,
                    text.as_deref(),
                );
                if task.ambiguous {
                    candidate.status = "ambiguous";
                }
                if text.is_none() {
                    report.note(
                        &origin,
                        "unavailable",
                        "Instruction cost could not be measured",
                    );
                }
                report.add(candidate);
            }
        }
    }
}
