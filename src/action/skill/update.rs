//! `ivar skill update [skills...]` — update external skills to their tracked ref.
//!
//! For each requested skill:
//! - **Authored** (local): no-op with a warning explaining why.
//! - **External**: re-download from the upstream repo and replace contents.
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
use crate::error::{Outcome, Report, Warning, WriteHuman};
use crate::infra::fs;

use super::super::discover_hall;
use super::install::{Downloaded, install, valid_id};

/// What `ivar skill update` needs.
#[derive(Debug, Clone)]
pub struct UpdateInput {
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
    let layout = discover_hall(ctx)?;

    let mut warnings = Vec::new();
    let mut processed = 0usize;
    // External skills installed by category, grouped by where new skills land.
    let mut category_sources: Vec<CategorySource> = Vec::new();

    for skill_name in &input.skills {
        // Look in both roots — a personal skill can be external too, and
        // updating it must work without naming its root.
        let Some((skill_dir, root)) = super::enumerate::resolve(&layout, skill_name)? else {
            continue;
        };
        let skill_file = skill_dir.join("SKILL.md");

        // A directory without a SKILL.md is not a skill; skip it silently.
        if !fs::exists(&skill_file)? {
            continue;
        }

        let raw = fs::read_text(&skill_file)?.ok_or_else(|| {
            crate::error::Failure::failed(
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
                match refresh(ctx, &layout, &skill_dir, ext, &fm) {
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
            crate::domain::skill::SkillRoot::Hall => layout.hall_skills(),
            crate::domain::skill::SkillRoot::Local => layout.hall_skills_local(),
        };
        install_new_in_categories(
            ctx,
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

/// A repo, ref and category choice that `update` re-scans for new skills,
/// and the root they install into.
/// Sources are keyed on (repo, ref, root); `ext.categories` is the union of
/// the categories chosen by every skill sharing that key.
#[derive(Debug)]
struct CategorySource {
    ext: crate::domain::skill::ExternalRef,
    root: crate::domain::skill::SkillRoot,
}

fn record_category_source(
    sources: &mut Vec<CategorySource>,
    ext: &crate::domain::skill::ExternalRef,
    root: crate::domain::skill::SkillRoot,
) {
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
    fn matches(
        &self,
        ext: &crate::domain::skill::ExternalRef,
        root: crate::domain::skill::SkillRoot,
    ) -> bool {
        self.root == root && self.ext.repo == ext.repo && self.ext.git_ref == ext.git_ref
    }
}

/// Install the skills of `ext.repo` that are in `ext.categories` and not yet
/// in either skills root. Installed ids go to `added`; failures become
/// warnings so one bad skill neither drops the others nor hides what was added.
fn install_new_in_categories(
    ctx: &Ctx,
    layout: &crate::store::layout::Layout,
    target_root: &camino::Utf8Path,
    ext: &crate::domain::skill::ExternalRef,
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
    let tarball_bytes = match ctx.fetch_tarball(&ext.repo, &ext.git_ref) {
        Ok(b) => b,
        Err(e) => return fail(&ext.repo, e.to_string()),
    };
    let temp_dir = match fs::TempDir::new() {
        Ok(t) => t,
        Err(e) => return fail(&ext.repo, e.to_string()),
    };
    if let Err(e) = super::extract_tarball_into(&tarball_bytes, temp_dir.path()) {
        return fail(&ext.repo, e.to_string());
    }
    let candidates = match super::add::discover_candidates(temp_dir.path(), &ext.repo) {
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
                    source: &crate::domain::skill::ExternalRef {
                        path: candidate.path.clone(),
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
    layout: &crate::store::layout::Layout,
    skill_dir: &camino::Utf8Path,
    ext: &crate::domain::skill::ExternalRef,
    fm: &crate::domain::skill::SkillFrontmatter,
) -> Result<(), String> {
    let (Some(root), Some(name)) = (skill_dir.parent(), skill_dir.file_name()) else {
        return Err(format!("`{skill_dir}` is not a skill directory"));
    };
    let id = valid_id(name).map_err(|e| e.to_string())?;

    // Fetch tarball from GitHub and extract it into a temp directory.
    let tarball_bytes = ctx
        .fetch_tarball(&ext.repo, &ext.git_ref)
        .map_err(|e| e.to_string())?;
    let temp_dir = fs::TempDir::new().map_err(|e| e.to_string())?;
    super::extract_tarball_into(&tarball_bytes, temp_dir.path()).map_err(|e| e.to_string())?;

    let repo_root = super::find_repo_root(temp_dir.path());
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
            source: ext,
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
