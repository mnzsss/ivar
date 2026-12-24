//! `ivar skill update [skills...]` — update external skills to their tracked ref.
//!
//! Without names, every external skill of both roots is updated. For each
//! skill named:
//! - **Authored** (local): no-op with a warning explaining why.
//! - **External**: re-download from the upstream repo and replace contents.
//! - A name no skill has: a warning, and the others go on.
//!
//! A skill installed by category also records the categories chosen. After the
//! per-skill refresh, `update` fetches each such repo once more and installs
//! the skills that joined those categories upstream since.
//!
//! One failing skill does not abort the batch — failures are collected as
//! warnings inside the `Ok` channel.

use std::io;

use camino::Utf8PathBuf;
use serde::Serialize;

use crate::action::Ctx;
use crate::domain::name::RepoName;
use crate::domain::skill::{ExternalRef, SkillFrontmatter, SkillRoot, Source};
use crate::error::{Failure, Outcome, Report, Warning, WriteHuman};
use crate::infra::fs;
use crate::store::layout::Layout;

use super::download::Downloads;
use super::install::{Downloaded, install, valid_id};

/// What `ivar skill update` needs.
#[derive(Debug, Clone)]
pub struct UpdateInput {
    /// The skills to update; empty updates every external one.
    pub skills: Vec<String>,
}

/// What `ivar skill update` did.
#[derive(Debug, Clone, Serialize)]
pub struct UpdateOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// Number of skills processed.
    pub processed: usize,
    /// Ids of skills newly installed because they joined a chosen category.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
}

impl WriteHuman for UpdateOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(w, "Updated {} skill(s) in {}", self.processed, self.root)?;
        if !self.added.is_empty() {
            writeln!(
                w,
                "Added {} new skill(s): {}",
                self.added.len(),
                self.added.join(", ")
            )?;
        }
        Ok(())
    }
}

/// Update external skills to their tracked ref.
///
/// Authored skills are left alone with a warning. External skills are
/// re-downloaded from their upstream repo. One failure does not abort the batch.
pub fn update(ctx: &Ctx, input: &UpdateInput) -> Outcome<UpdateOutcome> {
    let layout = crate::action::global::hall_to_change(ctx, "update")?;

    let mut warnings = Vec::new();
    let mut processed = 0usize;
    // External skills installed by category, grouped by where new skills land.
    let mut category_sources: Vec<CategorySource> = Vec::new();
    let mut downloads = Downloads::default();

    for (skill_name, skill_dir, root) in targets(ctx, &layout, &input.skills, &mut warnings)? {
        let skill_name = skill_name.as_str();
        let skill_file = skill_dir.join("SKILL.md");

        // A directory without a SKILL.md is not a skill; skip it silently.
        if !fs::exists(&skill_file)? {
            continue;
        }

        let raw = fs::read_text(&skill_file)?.ok_or_else(|| {
            Failure::failed(
                "skill.update.read",
                format!("could not read SKILL.md for skill `{skill_name}`"),
            )
        })?;

        let fm = match crate::store::skill::parse_frontmatter(&raw) {
            Ok(Some(fm)) => fm,
            Ok(None) => {
                warnings.push(Warning::new(
                    "skill.update.no_source",
                    skill_name,
                    "no frontmatter found — skipping",
                ));
                processed += 1;
                continue;
            }
            Err(e) => {
                warnings.push(Warning::new(
                    "skill.update.parse_error",
                    skill_name,
                    format!("could not parse frontmatter: {e}"),
                ));
                processed += 1;
                continue;
            }
        };

        match fm.source {
            Some(ref ext) => {
                if !ext.categories.is_empty() {
                    record_category_source(&mut category_sources, ext, root);
                }
                // Attempt to re-download and extract from upstream.
                // This is best-effort — a failed download produces a warning, not a hard error.
                match refresh(ctx, &mut downloads, &layout, &skill_dir, ext, &fm) {
                    Ok(()) => {}
                    Err(e) => {
                        warnings.push(Warning::new(
                            "skill.update.download_failed",
                            skill_name,
                            format!("could not update: {e}"),
                        ));
                    }
                }
                processed += 1;
            }
            None => {
                // Authored skill — no-op.
                warnings.push(Warning::new(
                    "skill.update.authored_noop",
                    skill_name,
                    "authored skill — update is a no-op",
                ));
                processed += 1;
            }
        }
    }

    let mut added = Vec::new();
    for source in &category_sources {
        let target_root = match source.root {
            SkillRoot::Hall => layout.hall_skills(),
            SkillRoot::Local => layout.hall_skills_local(),
        };
        install_new_in_categories(
            ctx,
            &mut downloads,
            &layout,
            &target_root,
            &source.ext,
            &mut added,
            &mut warnings,
        );
    }

    let report = Report::new(UpdateOutcome {
        root: layout.root().to_path_buf(),
        processed,
        added,
    });

    if warnings.is_empty() {
        Ok(report)
    } else {
        Ok(Report::with_warnings(report.value, warnings))
    }
}

/// The skills to update, each as its id, its directory and its root.
///
/// Names are looked up in both roots: a personal skill can be external too,
/// and updating it must work without naming its root. Without names, authored
/// skills are left out silently, because there is nothing to update in them.
fn targets(
    ctx: &Ctx,
    layout: &Layout,
    names: &[String],
    warnings: &mut Vec<Warning>,
) -> Result<Vec<(String, Utf8PathBuf, SkillRoot)>, Failure> {
    let mut found = Vec::new();
    if names.is_empty() {
        for (dir, root) in [
            (layout.hall_skills(), SkillRoot::Hall),
            (layout.hall_skills_local(), SkillRoot::Local),
        ] {
            for skill in super::enumerate::enumerate(&dir, root)? {
                if matches!(skill.source, Source::External(_)) {
                    found.push((skill.id.to_string(), skill.dir, root));
                }
            }
        }
        return Ok(found);
    }
    for name in names {
        let known = match RepoName::new(name.as_str()) {
            Ok(_) => super::enumerate::resolve(layout, name)?,
            Err(_) => None,
        };
        match known {
            Some((dir, root)) => found.push((name.clone(), dir, root)),
            None => {
                let message = crate::action::global::global_command(ctx, "update", name)
                    .map_or_else(
                        || "no skill has this name; `ivar skill list` shows the names".to_owned(),
                        |command| format!("it is a global skill; run `{command}`"),
                    );
                warnings.push(Warning::new("skill.update.not_found", name, message));
            }
        }
    }
    Ok(found)
}

/// A repo, ref and category choice that `update` re-scans for new skills,
/// and the root they install into.
/// Sources are keyed on (repo, ref, root); `ext.categories` is the union of
/// the categories chosen by every skill sharing that key.
#[derive(Debug)]
struct CategorySource {
    ext: ExternalRef,
    root: SkillRoot,
}

fn record_category_source(sources: &mut Vec<CategorySource>, ext: &ExternalRef, root: SkillRoot) {
    match sources.iter_mut().find(|s| s.matches(ext, root)) {
        Some(existing) => {
            for c in &ext.categories {
                if !existing.ext.categories.contains(c) {
                    existing.ext.categories.push(c.clone());
                }
            }
        }
        None => sources.push(CategorySource {
            ext: ext.clone(),
            root,
        }),
    }
}

impl CategorySource {
    fn matches(&self, ext: &ExternalRef, root: SkillRoot) -> bool {
        self.root == root && self.ext.repo == ext.repo && self.ext.git_ref == ext.git_ref
    }
}

/// Install the skills of `ext.repo` that are in `ext.categories` and not yet
/// in either skills root. Installed ids go to `added`; failures become
/// warnings so one bad skill neither drops the others nor hides what was added.
fn install_new_in_categories(
    ctx: &Ctx,
    downloads: &mut Downloads,
    layout: &Layout,
    target_root: &camino::Utf8Path,
    ext: &ExternalRef,
    added: &mut Vec<String>,
    warnings: &mut Vec<Warning>,
) {
    let mut fail = |subject: &str, e: String| {
        warnings.push(Warning::new(
            "skill.update.categories_failed",
            subject,
            format!("could not install new skills in the chosen categories: {e}"),
        ));
    };
    let candidates = match downloads
        .get(ctx, &ext.repo, &ext.git_ref)
        .and_then(|dir| super::add::discover_candidates(dir, &ext.repo))
    {
        Ok(c) => c,
        Err(e) => return fail(&ext.repo, e.to_string()),
    };
    for candidate in candidates {
        if !candidate
            .categories
            .iter()
            .any(|c| ext.categories.contains(c))
        {
            continue;
        }
        // An id already in a root is either this skill (refreshed above) or
        // another skill's: never overwrite it.
        match super::enumerate::resolve(layout, &candidate.id) {
            Ok(Some(_)) => continue,
            Ok(None) => {}
            Err(e) => {
                fail(&candidate.id, e.to_string());
                continue;
            }
        }
        let installed = valid_id(&candidate.id).and_then(|id| {
            install(
                layout,
                target_root,
                &Downloaded {
                    id: &id,
                    repo_root: &candidate.repo_root,
                    dir: &candidate.dir,
                    description: candidate.description.as_deref(),
                    source: &ExternalRef {
                        path: candidate.path.clone(),
                        // The commit of an installed skill names no version of this one.
                        sha: None,
                        ..ext.clone()
                    },
                    repos: None,
                },
            )
        });
        match installed {
            Ok(_) => added.push(candidate.id),
            Err(e) => fail(&candidate.id, e.to_string()),
        }
    }
}

/// Best-effort: fetch the latest from the upstream repo and put it in the
/// place of `skill_dir`.
///
/// Returns `Err` on network or extraction failure — the caller converts this to
/// a warning so one bad download never aborts the batch.
fn refresh(
    ctx: &Ctx,
    downloads: &mut Downloads,
    layout: &Layout,
    skill_dir: &camino::Utf8Path,
    ext: &ExternalRef,
    fm: &SkillFrontmatter,
) -> Result<(), String> {
    let (Some(root), Some(name)) = (skill_dir.parent(), skill_dir.file_name()) else {
        return Err(format!("`{skill_dir}` is not a skill directory"));
    };
    let id = valid_id(name).map_err(|e| e.to_string())?;

    let dir = downloads
        .get(ctx, &ext.repo, &ext.git_ref)
        .map_err(|e| e.to_string())?;
    let repo_root = super::find_repo_root(dir);
    let source_dir = repo_root.join(&ext.path);
    if !fs::exists(&source_dir).unwrap_or(false) {
        return Err(format!(
            "recorded path `{}` not found in repository `{}`",
            ext.path, ext.repo
        ));
    }
    install(
        layout,
        root,
        &Downloaded {
            id: &id,
            repo_root: &repo_root,
            dir: &source_dir,
            description: fm.description.as_deref(),
            // A hall follows the ref; a commit from a copied global skill would
            // name another version than the one installed here.
            source: &ExternalRef {
                sha: None,
                ..ext.clone()
            },
            // The scope is the hall's choice: the local value wins, even when empty.
            repos: Some(&fm.repos),
        },
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

#[cfg(test)]
#[path = "../../../tests/unit/action/skill/update.rs"]
mod tests;
