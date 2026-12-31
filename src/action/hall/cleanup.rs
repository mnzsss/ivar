//! `ivar cleanup` — remove work left behind, asking before anything is
//! deleted.

use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::action::repo::teardown::{forget_graph_rows, remove_repo_dir, repair_view_dir_symlinks};
use crate::action::sync::undeclared::assess;
use crate::domain::name::RepoName;
use crate::error::{Failure, Outcome, Report, Warning, WriteHuman};
use crate::git;
use crate::infra::fs;

use super::super::Ctx;
use super::{discover_hall, read_manifest};

/// What `ivar cleanup` would remove, or removed.
#[derive(Debug, Clone, Serialize)]
pub struct CleanupOutcome {
    /// The hall root.
    pub root: Utf8PathBuf,
    /// Everything removed.
    pub removed: Vec<String>,
    /// Everything declined (the user said no, or the run was not a tty).
    pub kept: Vec<String>,
    /// Repos forgotten in the graph database alongside their directory.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub graph_forgotten: Vec<String>,
}

impl WriteHuman for CleanupOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if self.removed.is_empty() && self.kept.is_empty() {
            writeln!(w, "Nothing to clean up in {}.", self.root)?;
            return Ok(());
        }
        for path in &self.removed {
            writeln!(w, "  removed {path}")?;
        }
        for path in &self.kept {
            writeln!(w, "  kept    {path}")?;
        }
        for repo in &self.graph_forgotten {
            writeln!(w, "  forgot  graph data of `{repo}`")?;
        }
        Ok(())
    }
}

/// Remove stale state, asking before anything is deleted.
///
/// Cleanup is interactive. It presents the safety assessment before asking to
/// remove each undeclared clone, including worktrees, view links and graph
/// data. A user can confirm removal even when the assessment found blockers.
/// A non-tty run lists candidates and keeps them all.
pub fn cleanup(ctx: &Ctx) -> Outcome<CleanupOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;

    let mut removed = Vec::new();
    let mut kept = Vec::new();
    let mut graph_forgotten = Vec::new();
    let mut warnings = Vec::new();

    let repos_dir = layout.repos_dir();
    if fs::is_dir(&repos_dir)? {
        for entry in fs::read_dir(&repos_dir)? {
            let Some(name) = entry.file_name() else {
                continue;
            };
            // A repo still in the manifest is not stale.
            if manifest
                .repos()
                .iter()
                .any(|repo| repo.name().as_str() == name)
            {
                continue;
            }
            let repo_dir = repos_dir.join(name);
            if !ctx.confirm.is_interactive() {
                kept.push(repo_dir.to_string());
                continue;
            }
            let real_dir = fs::is_real_dir(&repo_dir)?;
            let valid_name = RepoName::new(name).ok();
            if real_dir && valid_name.is_none() {
                kept.push(repo_dir.to_string());
                warnings.push(Warning::new(
                    "cleanup.invalid_repo_name",
                    name,
                    "invalid repo directory name",
                ));
                continue;
            }
            let facts = if real_dir {
                let assessment = assess(&git::System, &layout, name);
                if assessment.blockers.is_empty() {
                    "safe to remove".to_owned()
                } else {
                    assessment.facts()
                }
            } else {
                "loose file or symlink".to_owned()
            };
            if ask_remove(ctx, &repo_dir, &facts)? {
                if let Some(repo) = valid_name.filter(|_| real_dir) {
                    let mut steps = Vec::new();
                    let before = warnings.len();
                    const CODE: &str = "cleanup.repo_teardown_failed";
                    repair_view_dir_symlinks(&layout, &repo, &mut steps, &mut warnings, CODE)?;
                    if warnings.len() == before {
                        remove_repo_dir(
                            &layout,
                            &repo,
                            repo.as_str(),
                            &mut steps,
                            &mut warnings,
                            CODE,
                        )?;
                    }
                    if warnings.len() != before {
                        kept.push(repo_dir.to_string());
                        continue;
                    }
                } else {
                    fs::remove_path(&repo_dir)?;
                }
                removed.push(repo_dir.to_string());
                match forget_graph_rows(&layout, name, true) {
                    Ok(true) => graph_forgotten.push(name.to_owned()),
                    Ok(false) => {}
                    Err(reason) => warnings.push(Warning::new(
                        "graph.repo_not_forgotten",
                        name,
                        format!(
                            "graph data was not forgotten: {}; run `ivar graph index`",
                            reason.what
                        ),
                    )),
                }
            } else {
                kept.push(repo_dir.to_string());
            }
        }
    }

    Ok(Report::with_warnings(
        CleanupOutcome {
            root: layout.root().to_path_buf(),
            removed,
            kept,
            graph_forgotten,
        },
        warnings,
    ))
}

/// Ask before removing `path`. Returns `true` to remove, `false` to keep.
///
/// The seam answers `false` whenever this run may not prompt — non-tty, `$CI`,
/// or `--json` — so cleanup never deletes without a human looking at the
/// question.
fn ask_remove(ctx: &Ctx, path: &Utf8Path, facts: &str) -> Result<bool, Failure> {
    ctx.confirm(&format!("Remove `{path}` ({facts})?"), None)
}
