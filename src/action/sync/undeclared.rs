//! Conservative inspection of repo stores absent from the manifest.

use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};

use crate::action::read_manifest;
use crate::action::repo::teardown::{
    features_promoting, forget_repo_in_graph, record_step, remove_repo_dir,
    repair_view_dir_symlinks, view_dir_references,
};
use crate::action::session::prune::{enumerate, is_dead, pending_lock};
use crate::domain::feature::Feature;
use crate::domain::name::RepoName;
use crate::error::{Failure, Warning};
use crate::git::Git;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

use super::Entry;

#[derive(Debug, Default)]
pub(crate) struct Assessment {
    pub blockers: Vec<String>,
    remote_unavailable: bool,
}

impl Assessment {
    fn check<T, E: std::fmt::Display>(&mut self, fact: &str, result: Result<T, E>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                self.blockers.push(format!("cannot check {fact}: {error}"));
                None
            }
        }
    }

    pub(crate) fn facts(&self) -> String {
        self.blockers.join("; ")
    }
}

pub(crate) fn candidates(
    layout: &Layout,
    manifest: &Manifest,
) -> Result<Vec<Utf8PathBuf>, Failure> {
    let dir = layout.repos_dir();
    let mut candidates = Vec::new();
    if fs::is_real_dir(&dir)? {
        for path in fs::read_dir(&dir)? {
            if fs::is_real_dir(&path)?
                && !manifest
                    .repos()
                    .iter()
                    .any(|repo| Some(repo.name().as_str()) == path.file_name())
            {
                candidates.push(path);
            }
        }
    }
    Ok(candidates)
}

pub(crate) fn assess(git: &impl Git, layout: &Layout, name: &str) -> Assessment {
    inspect(git, layout, name, true)
}

pub(crate) fn assess_local(git: &impl Git, layout: &Layout, name: &str) -> Assessment {
    inspect(git, layout, name, false)
}

fn inspect(git: &impl Git, layout: &Layout, name: &str, check_remote: bool) -> Assessment {
    let mut result = Assessment::default();
    let Ok(name) = RepoName::new(name) else {
        result.blockers.push("invalid repo name".to_owned());
        return result;
    };
    let dir = layout.repo_dir(&name);
    match result.check("repo directory", fs::is_real_dir(&dir)) {
        Some(true) => {}
        Some(false) => {
            result
                .blockers
                .push("path is not a real repo directory".to_owned());
            return result;
        }
        None => return result,
    }
    if result
        .check("repo directory contents", fs::read_dir(&dir))
        .is_some_and(|paths| paths.is_empty())
    {
        return result;
    }
    references(layout, &name, &mut result);
    let bare = layout.repo_bare(&name);
    if !matches!(
        result.check("bare clone directory", fs::is_real_dir(&bare)),
        Some(true)
    ) {
        result
            .blockers
            .push("missing real .bare directory".to_owned());
        return result;
    }
    let mut tips = Vec::new();
    inspect_worktrees(git, &dir, &bare, &mut result, &mut tips);
    if result.check("stash", git.has_stash(&bare)) == Some(true) {
        result.blockers.push("stash exists".to_owned());
    }
    if check_remote {
        inspect_refs(git, &bare, &mut result, tips);
    }
    result
}

fn references(layout: &Layout, name: &RepoName, result: &mut Assessment) {
    match features_promoting(layout, name, Feature::read_only) {
        Ok(features) => result.blockers.extend(
            features
                .iter()
                .map(|feature| format!("promoted into feature `{}`", feature.name)),
        ),
        Err(error) => result
            .blockers
            .push(format!("cannot check feature promotions: {}", error.what)),
    }
    match enumerate(layout) {
        Ok(sessions) => {
            for session in sessions {
                match view_dir_references(&session.view_dir, name) {
                    Ok(true) if !is_dead(&session) => result.blockers.push(format!(
                        "referenced by live session view dir `{}`",
                        session.view_dir
                    )),
                    Ok(true) => {
                        if let Some(Some(lock)) = result
                            .check("pending session conversion", pending_lock(layout, &session))
                        {
                            result.blockers.push(format!(
                                "session view dir `{}` has pending conversion `{lock}`",
                                session.view_dir
                            ));
                        }
                    }
                    Ok(false) => {}
                    Err(error) => result.blockers.push(format!(
                        "cannot check session view dir `{}`: {}",
                        session.view_dir, error.what
                    )),
                }
            }
        }
        Err(error) => result
            .blockers
            .push(format!("cannot enumerate sessions: {}", error.what)),
    }
}

fn inspect_worktrees(
    git: &impl Git,
    dir: &Utf8Path,
    bare: &Utf8Path,
    result: &mut Assessment,
    tips: &mut Vec<(String, String)>,
) {
    let Some(dir) = result.check("repo directory location", fs::canonicalize(dir)) else {
        return;
    };
    let Some(worktrees) = result.check("registered worktrees", git.list_worktrees(bare)) else {
        return;
    };
    let bare_path = dir.join(".bare");
    let mut registered = vec![bare_path.clone()];
    for tree in worktrees {
        if tree.path == bare_path {
            continue;
        }
        let label = format!("worktree `{}`", tree.path);
        if tree.path == dir || !tree.path.starts_with(&dir) || tree.path.starts_with(&bare_path) {
            result.blockers.push(format!(
                "{label} is outside the repo's checkout directories"
            ));
            continue;
        }
        if !tree.detached && tree.branch.is_none() {
            result.blockers.push(format!("cannot read HEAD of {label}"));
        }
        if tree.detached {
            match tree.head {
                Some(head) => tips.push((format!("detached {label}"), head)),
                None => result
                    .blockers
                    .push(format!("cannot read detached HEAD of {label}")),
            }
        }
        if tree.prunable {
            continue;
        }
        registered.push(tree.path.clone());
        if !real_checkout(&tree.path, &dir, result) {
            continue;
        }
        let admin = result.check(
            &format!("Git registration for {label}"),
            git.worktree_git_dir(&tree.path),
        );
        if let Some(admin) = admin
            && result
                .check("worktree metadata location", fs::canonicalize(&admin))
                .is_some_and(|admin| !admin.starts_with(bare_path.join("worktrees")))
        {
            result
                .blockers
                .push(format!("{label} belongs to a different Git repository"));
            continue;
        }
        // Ignored files are disposable here, as in default-worktree retirement.
        if result.check(&label, git.worktree_dirty(&tree.path)) == Some(true) {
            result
                .blockers
                .push(format!("{label} has uncommitted or untracked changes"));
        }
    }
    inspect_contents(&dir, &registered, result);
}

fn real_checkout(path: &Utf8Path, root: &Utf8Path, result: &mut Assessment) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let mut dir = root.to_path_buf();
    for component in relative.components() {
        let camino::Utf8Component::Normal(name) = component else {
            result
                .blockers
                .push(format!("worktree path `{path}` is not normalized"));
            return false;
        };
        dir.push(name);
        if result.check("worktree directory", fs::is_real_dir(&dir)) != Some(true) {
            result.blockers.push(format!(
                "worktree directory `{dir}` is missing or not a real directory"
            ));
            return false;
        }
    }
    true
}

fn inspect_contents(dir: &Utf8Path, registered: &[Utf8PathBuf], result: &mut Assessment) {
    if let Some(paths) = result.check(&format!("contents of `{dir}`"), fs::read_dir(dir)) {
        for path in paths {
            if registered.contains(&path) {
                continue;
            }
            if registered.iter().any(|tree| tree.starts_with(&path))
                && result.check("checkout parent directory", fs::is_real_dir(&path)) == Some(true)
            {
                inspect_contents(&path, registered, result);
            } else {
                result.blockers.push(format!("unregistered path `{path}`"));
            }
        }
    }
}

fn inspect_refs(
    git: &impl Git,
    bare: &Utf8Path,
    result: &mut Assessment,
    mut tips: Vec<(String, String)>,
) {
    // Repo add clones before writing the manifest. An unborn bare may still be in flight.
    if let Some(branches) = result.check("local branches", git.list_branches_strict(bare)) {
        if branches.is_empty() {
            result
                .blockers
                .push("bare clone has no local branches".to_owned());
        }
        for branch in branches {
            let label = format!("branch `{branch}`");
            if let Some(tip) = result.check(
                &label,
                git.revision_commit(bare, &format!("refs/heads/{branch}")),
            ) {
                tips.push((label, tip));
            }
        }
    }
    let tags = result
        .check("local tags", git.local_tags(bare))
        .unwrap_or_default();
    let refs = match git.origin_refs(bare) {
        Ok(Some(refs)) => refs,
        Ok(None) => {
            result.remote_unavailable = true;
            result
                .blockers
                .push("origin did not respond or no longer exists".to_owned());
            return;
        }
        Err(error) => {
            result
                .blockers
                .push(format!("cannot check origin: {error}"));
            return;
        }
    };
    for (name, oid) in tags {
        if refs.get(&name) != Some(&oid) {
            let label = format!("tag `{name}`");
            if let Some(tip) = result.check(&label, git.revision_commit(bare, &name)) {
                tips.push((label, tip));
            }
        }
    }
    check_containment(git, bare, &refs, tips, result);
}

fn check_containment(
    git: &impl Git,
    bare: &Utf8Path,
    refs: &BTreeMap<String, String>,
    tips: Vec<(String, String)>,
    result: &mut Assessment,
) {
    let heads: Vec<_> = refs
        .iter()
        .filter(|(name, _)| name.starts_with("refs/heads/"))
        .map(|(_, oid)| oid)
        .collect();
    let known: Vec<_> = heads
        .iter()
        .copied()
        .filter(|oid| git.revision_commit(bare, oid).is_ok())
        .collect();
    for (label, tip) in tips {
        if heads.iter().any(|oid| **oid == tip) {
            continue;
        }
        let mut contained = false;
        for head in &known {
            if result.check(
                &format!("ancestry of {label}"),
                git.is_ancestor(bare, &tip, head),
            ) == Some(true)
            {
                contained = true;
                break;
            }
        }
        if !contained {
            result
                .blockers
                .push(format!("{label} has a commit not proven to be on origin"));
        }
    }
}

pub(super) fn reconcile_undeclared(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    entries: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
) {
    const FAILED: &str = "sync.undeclared_repo_step_failed";
    let paths = match candidates(layout, manifest) {
        Ok(paths) => paths,
        Err(error) => {
            warnings.push(Warning::new(
                "sync.undeclared_repo_kept",
                "repo store",
                format!(
                    "cannot inspect repo store: {}; inspect it, then run `ivar cleanup`",
                    error.what
                ),
            ));
            return;
        }
    };
    for path in paths {
        let Some(raw_name) = path.file_name() else {
            continue;
        };
        let surface = format!("repo {raw_name}");
        let assessment = assess(git, layout, raw_name);
        if !assessment.blockers.is_empty() {
            let warning = Warning::new(
                "sync.undeclared_repo_kept",
                &surface,
                format!(
                    "{}; inspect it, then run `ivar cleanup`",
                    assessment.facts()
                ),
            );
            // An offline origin alone preserves sync's existing exit status.
            warnings.push(
                if assessment.remote_unavailable && assessment.blockers.len() == 1 {
                    warning.advisory()
                } else {
                    warning
                },
            );
            continue;
        }
        let Ok(name) = RepoName::new(raw_name) else {
            continue;
        };
        let label = format!(".ivar/repos/{name}/");
        // Repo add can declare this store while the remote check is running.
        match read_manifest(layout) {
            Ok(current) if current.repos().iter().any(|repo| repo.name() == &name) => continue,
            Ok(_) => {}
            Err(error) => {
                record_step(entries, warnings, FAILED, &surface, label, error);
                break;
            }
        }
        let before = warnings.len();
        if let Err(error) = repair_view_dir_symlinks(layout, &name, entries, warnings, FAILED) {
            record_step(entries, warnings, FAILED, &surface, label, error);
            continue;
        }
        if warnings.len() == before {
            // Keep the directory available for a retry if graph teardown fails.
            forget_repo_in_graph(layout, &name, entries, warnings, FAILED);
        }
        if warnings.len() == before
            && let Err(error) = remove_repo_dir(layout, &name, &surface, entries, warnings, FAILED)
        {
            record_step(entries, warnings, FAILED, &surface, label, error);
        }
    }
}
