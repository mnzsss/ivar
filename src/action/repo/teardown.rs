//! Shared teardown of a repo store, its view links, and its graph rows.

use camino::{Utf8Path, Utf8PathBuf};

use crate::action::sync::{Change, Entry};
use crate::domain::feature::Feature;
use crate::domain::name::{FeatureName, RepoName};
use crate::error::{Failure, Warning};
use crate::infra::fs;
use crate::store::graph::db::GraphDb;
use crate::store::layout::Layout;

// 3. Repair every live view dir: the `repos/<name>` symlink is now dangling,
//    and with the repo gone the repair is to unlink it.
pub(crate) fn repair_view_dir_symlinks(
    layout: &Layout,
    name: &RepoName,
    steps: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
    code: &'static str,
) -> Result<(), Failure> {
    for view_dir in live_view_dirs(layout)? {
        for candidate in view_repo_links(&view_dir, name) {
            if matches!(fs::read_symlink(&candidate)?, fs::SymlinkTarget::Target(_)) {
                match fs::remove_file(&candidate) {
                    Ok(()) => steps.push(Entry::new(
                        "view dir",
                        candidate.to_string(),
                        Change::Removed,
                    )),
                    Err(error) => record_step(
                        steps,
                        warnings,
                        code,
                        "view dir",
                        candidate.to_string(),
                        error.into(),
                    ),
                }
            }
        }
    }
    Ok(())
}

// 4. The repo's whole store dir: the bare clone, the default worktree, and
//    any worktree step 1 could not remove. Idempotent — absent is fine.
pub(crate) fn remove_repo_dir(
    layout: &Layout,
    name: &RepoName,
    surface: &str,
    steps: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
    code: &'static str,
) -> Result<(), Failure> {
    let repo_dir = layout.repo_dir(name);
    if fs::exists(&repo_dir)? {
        match fs::remove_path(&repo_dir) {
            Ok(()) => steps.push(Entry::new(
                surface,
                format!(".ivar/repos/{name}/"),
                Change::Removed,
            )),
            Err(error) => record_step(
                steps,
                warnings,
                code,
                surface,
                format!(".ivar/repos/{name}/"),
                error.into(),
            ),
        }
    } else {
        steps.push(Entry::new(
            surface,
            format!(".ivar/repos/{name}/"),
            Change::Unchanged,
        ));
    }
    Ok(())
}

// 5. The repo's rows in the code graph.
pub(crate) fn forget_repo_in_graph(
    layout: &Layout,
    name: &RepoName,
    steps: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
    code: &'static str,
) {
    match forget_graph_rows(layout, name.as_str(), false) {
        Ok(true) => steps.push(Entry::new("graph", name.to_string(), Change::Removed)),
        Ok(false) => {}
        Err(failure) => record_step(steps, warnings, code, "graph", name.to_string(), failure),
    }
}

pub(crate) fn forget_graph_rows(
    layout: &Layout,
    name: &str,
    existing_only: bool,
) -> Result<bool, Failure> {
    let graph_db = crate::action::graph::graph_db_path(layout)?;
    if !graph_db.is_file() {
        return Ok(false);
    }
    let _lock = crate::action::graph::lock_index(layout)?;
    forget_graph_rows_locked(&graph_db, name, existing_only)
}

/// Forget rows while the caller holds the graph index lock.
pub(crate) fn forget_graph_rows_locked(
    graph_db: &Utf8Path,
    name: &str,
    existing_only: bool,
) -> Result<bool, Failure> {
    if !graph_db.is_file() {
        return Ok(false);
    }
    let forget = || {
        let db = GraphDb::open(graph_db.as_std_path())?;
        if existing_only && db.get_repo(name)?.is_none() {
            return Ok(false);
        }
        db.forget_repo(name)?;
        Ok(true)
    };
    forget().map_err(|error: crate::store::graph::db::GraphDbError| {
        Failure::failed("graph.forget_failed", error.to_string())
    })
}

/// Every feature that promotes `name`, read from disk.
pub(crate) fn features_promoting(
    layout: &Layout,
    name: &RepoName,
    read_feature: impl Fn(&Layout, &FeatureName) -> Result<Option<Feature>, Failure>,
) -> Result<Vec<Feature>, Failure> {
    let mut features = Vec::new();
    for feature_name in feature_names(layout)? {
        if let Some(feature) = read_feature(layout, &feature_name)?
            && feature.is_promoted(name)
        {
            features.push(feature);
        }
    }
    Ok(features)
}

/// Every feature directory name in the hall, sorted.
fn feature_names(layout: &Layout) -> Result<Vec<FeatureName>, Failure> {
    let dir = layout.features_dir();
    if !fs::is_dir(&dir)? {
        return Ok(Vec::new());
    }
    let mut names = Vec::new();
    for entry in fs::read_dir(&dir)? {
        let Some(file_name) = entry.file_name() else {
            continue;
        };
        if let Ok(name) = FeatureName::new(file_name) {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// Every live session view dir: feature sessions under each feature, plus
/// discovery sessions. "Live" means the view dir exists — liveness does not
/// depend on any running process.
pub(crate) fn live_view_dirs(layout: &Layout) -> Result<Vec<Utf8PathBuf>, Failure> {
    let mut dirs = Vec::new();

    for feature in feature_names(layout)? {
        let sessions = layout.feature_dir(&feature).join("sessions");
        if fs::is_dir(&sessions)? {
            dirs.extend(fs::read_dir(&sessions)?);
        }
    }

    let sessions = layout.discovery_sessions_dir();
    if fs::is_dir(&sessions)? {
        dirs.extend(fs::read_dir(&sessions)?);
    }

    dirs.sort();
    Ok(dirs)
}

fn view_repo_links(view_dir: &Utf8Path, name: &RepoName) -> [Utf8PathBuf; 2] {
    [
        view_dir.join(name.as_str()),
        view_dir.join("repos").join(name.as_str()),
    ]
}

/// Whether `view_dir` references `name`: a symlink named after the repo — or
/// under a `repos/` subdir, the valhalla view-dir shape — pointing somewhere.
pub(crate) fn view_dir_references(view_dir: &Utf8Path, name: &RepoName) -> Result<bool, Failure> {
    for candidate in view_repo_links(view_dir, name) {
        if matches!(fs::read_symlink(&candidate)?, fs::SymlinkTarget::Target(_)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Turn a best-effort teardown step's [`Failure`] into a report entry plus a
/// warning, and keep going — the warning is what makes the process exit `1`
/// instead of pretending the teardown was clean.
pub(crate) fn record_step(
    steps: &mut Vec<Entry>,
    warnings: &mut Vec<Warning>,
    code: &'static str,
    surface: &str,
    label: String,
    failure: Failure,
) {
    steps.push(Entry::new(surface, label, Change::Failed).detail(failure.what.clone()));
    warnings.push(Warning::new(code, surface, failure.what));
}
