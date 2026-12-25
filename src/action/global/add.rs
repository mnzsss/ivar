//! Install GitHub skills as pinned pointers in the global repository.

use crate::action::Ctx;
use crate::action::global::change::{Change, Done, GlobalChange};
use crate::action::skill::{self, add::AddInput, download::Downloads};
use crate::domain::global::is_github_repo;
use crate::domain::skill::ExternalRef;
use crate::error::{Failure, Outcome};
use crate::infra::fs;

use super::{Global, refuse_hall_options};

/// Add selected GitHub skills to the global repository.
pub fn add(ctx: &Ctx, input: &AddInput) -> Outcome<GlobalChange> {
    refuse_hall_options(&[("--hall", input.hall), ("--repos", !input.repos.is_empty())])?;
    let mut source =
        skill::source::parse_source(&input.repo, input.path.as_deref(), input.ref_.as_deref())?;
    if !is_github_repo(&source.repo) {
        return Err(Failure::blocked(
            "skill.add.invalid_source",
            format!("`{}` is not the name of a GitHub repository", source.repo),
        )
        .expected("owner/repo"));
    }
    let mut global = Global::read(ctx)?;
    global.skills()?;
    let ref_name = if source.git_ref.is_empty() {
        "HEAD"
    } else {
        &source.git_ref
    };
    let commit = ctx.resolve_commit(&source.repo, ref_name)?;
    let mut downloads = Downloads::default();
    let repo_dir = downloads.get(ctx, &source.repo, &commit)?;
    let candidates = skill::add::discover_candidates(repo_dir, &source.repo)?;
    let candidates = skill::add::select_candidates(&source, candidates)?;
    let (candidates, categories) =
        skill::add::choose_categories(ctx, &source, &input.categories, candidates)?;
    source.categories = categories;
    let (installable, skipped) = skill::add::split_installed(candidates, |id| {
        Ok(global.taken(id)?.then(|| global.layout.skill(id)))
    })?;
    let selected = if installable.is_empty() {
        Vec::new()
    } else {
        skill::add::choose_skills(ctx, &source.repo, &installable)?
    };
    let selected = selected
        .into_iter()
        .map(|candidate| {
            let id = skill::install::valid_id(&candidate.id)?;
            Ok((id, candidate))
        })
        .collect::<Result<Vec<_>, Failure>>()?;

    global = Global::write(ctx)?;
    global.skills()?;
    let mut prepared = Vec::new();
    let mut unchanged = skipped
        .into_iter()
        .map(|skill| skill.id)
        .collect::<Vec<_>>();
    let mut staged_ids: Vec<String> = Vec::new();
    for (id, candidate) in selected {
        if global.taken(id.as_str())? {
            unchanged.push(id.to_string());
            continue;
        }
        let external = ExternalRef {
            repo: source.repo.clone(),
            path: if candidate.path.is_empty() {
                ".".to_owned()
            } else {
                candidate.path.clone()
            },
            git_ref: ref_name.to_owned(),
            sha: Some(commit.clone()),
            categories: source.categories.clone(),
        };
        let download_dir = global.layout.downloads(id.as_str());
        let same_download = staged_ids.iter().try_fold(false, |same, prior| {
            Ok::<_, Failure>(
                same || fs::is_same_entry(&download_dir, &global.layout.downloads(prior))?,
            )
        })?;
        if same_download {
            unchanged.push(id.to_string());
            continue;
        }
        global.download(ctx, &mut downloads, id.as_str(), &external, &commit)?;
        prepared.push((id.to_string(), external));
        staged_ids.push(id.to_string());
    }
    let ids = prepared
        .iter()
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    global.forget_disabled(&ids)?;
    let mut changed = Vec::new();
    for (id, external) in prepared {
        global.write_pointer(id.as_str(), &external)?;
        changed.push(id.clone());
    }
    global.finish(
        Change::Added,
        Done {
            changed,
            unchanged,
            ..Done::default()
        },
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/add.rs"]
mod tests;
