//! `ivar skill add <source> [--path] [--ref] [--category] [--repos] [--hall]` — install external skills.
//!
//! Downloads the repository tarball from GitHub, scans for candidate skills
//! (folders directly containing a `SKILL.md`), keeps the skills at or under `--path`
//! if specified, prompts for multi-selection if multiple skills are found, and copies the chosen
//! skill folder(s) into `.ivar/skills-local/<id>/` (or `.ivar/skills/<id>/` with `--hall`).
//!
//! A repo whose skills declare categories (see [`super::enumerate::declared_categories`])
//! asks which categories to install before listing skills; `--category` answers
//! that without a prompt. The chosen categories are recorded on each installed
//! skill so `ivar skill update` can install the skills that join them later.
//!
//! Skips a skill whose id already exists in either root and reports it, and
//! refuses when multiple candidates in the same repo share an id.

use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::action::Ctx;
use crate::action::confirm::SelectOption;
use crate::domain::name::RepoName;
use crate::domain::skill::ExternalRef;
use crate::error::{Failure, FixAction, Outcome, Report, WriteHuman};
use crate::infra::frontmatter;
use crate::infra::fs;
use crate::store::manifest::Manifest;

use super::super::{discover_hall, read_manifest};
use super::source::parse_source;

/// What `ivar skill add` needs.
#[derive(Debug, Clone)]
pub struct AddInput {
    pub repo: String,
    pub path: Option<String>,
    pub ref_: Option<String>,
    /// Categories to install, from `--category`. Empty asks (or refuses, when
    /// nobody can be asked) if the repo declares categories.
    pub categories: Vec<String>,
    /// Repos every installed skill is scoped to, from `--repos`. Each must be
    /// a repo of the hall's `ivar.json`. Empty leaves the skills hall-wide.
    pub repos: Vec<String>,
    /// Install into the committed hall root instead of the personal one.
    pub hall: bool,
}

/// Information about an installed skill.
#[derive(Debug, Clone, Serialize)]
pub struct InstalledSkill {
    pub id: RepoName,
    pub skill_file: Utf8PathBuf,
}

/// A skill left alone because its id already exists in a skills root.
#[derive(Debug, Clone, Serialize)]
pub struct SkippedSkill {
    pub id: String,
    pub path: Utf8PathBuf,
}

/// What `ivar skill add` did.
#[derive(Debug, Clone, Serialize)]
pub struct AddOutcome {
    /// The hall root this ran against.
    pub root: Utf8PathBuf,
    /// Installed skills.
    pub skills: Vec<InstalledSkill>,
    /// Skills not installed because they already exist.
    pub skipped: Vec<SkippedSkill>,
}

impl WriteHuman for AddOutcome {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        match self.skills.as_slice() {
            [] => {}
            [only] => writeln!(
                w,
                "Added skill `{}` from {} at {}",
                only.id, only.skill_file, self.root
            )?,
            many => {
                writeln!(w, "Added {} skill(s) to {}:", many.len(), self.root)?;
                for skill in many {
                    writeln!(w, "  - `{}` from {}", skill.id, skill.skill_file)?;
                }
            }
        }
        for skill in &self.skipped {
            writeln!(
                w,
                "Skipped `{}`: already exists at {}",
                skill.id, skill.path
            )?;
        }
        Ok(())
    }
}

/// A candidate skill found inside an extracted repo tarball.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CandidateSkill {
    pub id: String,
    pub path: String,
    pub description: Option<String>,
    pub dir: Utf8PathBuf,
    /// Categories the skill declares; see [`super::enumerate::declared_categories`].
    pub categories: Vec<String>,
}

/// Discover all `SKILL.md` candidate skills inside an extracted repository.
pub(super) fn discover_candidates(temp_dir: &Utf8Path) -> Result<Vec<CandidateSkill>, Failure> {
    let repo_root = super::find_repo_root(temp_dir);
    let mut candidates = Vec::new();

    for entry in walkdir::WalkDir::new(repo_root.as_std_path()) {
        let entry = match entry {
            Ok(e) => e,
            Err(err) => {
                return Err(Failure::failed(
                    "skill.add.scan_error",
                    format!("error scanning extracted repository: {err}"),
                ));
            }
        };

        if entry.file_type().is_file() && entry.file_name() == "SKILL.md" {
            let file_path = Utf8Path::from_path(entry.path()).ok_or_else(|| {
                Failure::failed("skill.add.path_utf8", "path is not valid UTF-8".to_owned())
            })?;

            let skill_dir = file_path.parent().ok_or_else(|| {
                Failure::failed(
                    "skill.add.invalid_skill_file",
                    "SKILL.md has no parent directory".to_owned(),
                )
            })?;

            let id = skill_dir.file_name().unwrap_or("skill").to_owned();

            let rel_path = if skill_dir == repo_root {
                String::new()
            } else {
                let rel = skill_dir.strip_prefix(&repo_root).map_err(|_| {
                    Failure::failed(
                        "skill.add.strip_prefix",
                        "could not resolve relative skill path".to_owned(),
                    )
                })?;
                rel.as_str().replace('\\', "/")
            };

            let text = fs::read_text(file_path).ok().flatten();
            let description = text.as_deref().and_then(|text| {
                crate::store::skill::parse_frontmatter(text)
                    .ok()
                    .flatten()
                    .and_then(|fm| fm.description)
            });
            let categories = text
                .as_deref()
                .map(|text| super::enumerate::declared_categories(text, &rel_path))
                .unwrap_or_default();

            candidates.push(CandidateSkill {
                id,
                path: rel_path,
                description,
                dir: skill_dir.to_path_buf(),
                categories,
            });
        }
    }

    Ok(candidates)
}

/// Install external skill(s) from a GitHub repository or subpath URL.
pub fn add(ctx: &Ctx, input: &AddInput) -> Outcome<AddOutcome> {
    let layout = discover_hall(ctx)?;
    let mut repos: Vec<String> = Vec::with_capacity(input.repos.len());
    for name in &input.repos {
        if !repos.contains(name) {
            repos.push(name.clone());
        }
    }
    if !repos.is_empty() {
        check_repos(&read_manifest(&layout)?, &repos)?;
    }

    let mut ext = parse_source(&input.repo, input.path.as_deref(), input.ref_.as_deref())?;
    let temp_dir = fetch_and_extract(ctx, &ext)?;
    let candidates = discover_candidates(temp_dir.path())?;
    let filtered = select_candidates(&ext, candidates)?;
    let (filtered, categories) = choose_categories(ctx, &ext, &input.categories, filtered)?;
    ext.categories = categories;
    let (installable, skipped) = split_installed(filtered, |id| {
        Ok(super::enumerate::resolve(&layout, id)?.map(|(dir, _root)| dir))
    })?;
    let chosen = if installable.is_empty() {
        Vec::new()
    } else {
        choose_skills(ctx, &ext.repo, &installable)?
    };

    let target_root = if input.hall {
        layout.hall_skills()
    } else {
        layout.hall_skills_local()
    };
    let mut installed = Vec::new();
    for c in chosen {
        installed.push(install_skill(&target_root, &ext, c, &repos)?);
    }

    let warnings = if installed.is_empty() {
        Vec::new()
    } else {
        match read_manifest(&layout) {
            Ok(manifest) => super::refresh_live_sessions(&layout, &manifest).1,
            Err(_) => Vec::new(),
        }
    };
    Ok(Report::with_warnings(
        AddOutcome {
            root: layout.root().to_path_buf(),
            skills: installed,
            skipped,
        },
        warnings,
    ))
}

/// Refuse a `--repos` name that is not a repo of the hall's manifest.
fn check_repos(manifest: &Manifest, repos: &[String]) -> Result<(), Failure> {
    let known: Vec<&str> = manifest.repos().iter().map(|r| r.name().as_str()).collect();
    let Some(missing) = repos.iter().find(|name| !known.contains(&name.as_str())) else {
        return Ok(());
    };
    let list = if known.is_empty() {
        "none (ivar.json declares no repos)".to_owned()
    } else {
        known.join(", ")
    };
    Err(Failure::blocked(
        "skill.add.unknown_repo",
        format!("`ivar.json` has no repo `{missing}`; available: {list}"),
    )
    .expected(format!("one of the repos in ivar.json: {list}"))
    .actual(format!("repo `{missing}`"))
    .fix(FixAction::safe(
        "skill.add.specify_repos",
        format!("Pass --repos with one of: {list}"),
    )))
}

fn fetch_and_extract(ctx: &Ctx, ext: &ExternalRef) -> Result<fs::TempDir, Failure> {
    let tarball_bytes = ctx.fetch_tarball(&ext.repo, &ext.git_ref)?;

    let temp_dir = fs::TempDir::new().map_err(|e| {
        Failure::failed(
            "skill.add.temp_dir",
            format!("could not create temporary directory: {e}"),
        )
    })?;

    super::extract_tarball_into(&tarball_bytes, temp_dir.path()).map_err(|e| {
        Failure::failed(
            "skill.add.extract_failed",
            format!("could not extract tarball: {e}"),
        )
    })?;

    Ok(temp_dir)
}

fn select_candidates(
    ext: &ExternalRef,
    candidates: Vec<CandidateSkill>,
) -> Result<Vec<CandidateSkill>, Failure> {
    let path = ext.path.trim_end_matches('/');
    let filtered: Vec<CandidateSkill> = if !path.is_empty() {
        candidates
            .into_iter()
            .filter(|c| c.path == path || c.path.starts_with(&format!("{}/", path)))
            .collect()
    } else {
        candidates
    };

    if filtered.is_empty() {
        if !ext.path.is_empty() {
            return Err(Failure::blocked(
                "skill.add.path_not_found",
                format!(
                    "no skill found at path `{}` in repository `{}`",
                    ext.path, ext.repo
                ),
            )
            .expected(format!(
                "a SKILL.md under path `{}` in `{}`",
                ext.path, ext.repo
            ))
            .actual("no SKILL.md found at that path")
            .fix(FixAction::safe(
                "skill.add.list_skills",
                "Run `ivar skill add <repo>` to see available skills in the repository.",
            )));
        }
        return Err(Failure::blocked(
            "skill.add.no_skills",
            format!("no skills found in repository `{}`", ext.repo),
        )
        .expected(format!(
            "at least one directory containing a SKILL.md in `{}`",
            ext.repo
        ))
        .actual("no SKILL.md found in repository")
        .fix(FixAction::safe(
            "skill.add.check_repo",
            "Verify that the repository contains a SKILL.md file.",
        )));
    }

    // Check for in-candidate duplicate IDs
    for (i, c1) in filtered.iter().enumerate() {
        for c2 in filtered.iter().skip(i + 1) {
            if c1.id == c2.id {
                return Err(Failure::blocked(
                    "skill.add.duplicate_id",
                    format!(
                        "multiple skills in repository `{}` share the same id `{}` (`{}` and `{}`); select one directly with --path",
                        ext.repo, c1.id, c1.path, c2.path
                    ),
                )
                .expected("unique skill ids across candidates")
                .actual(format!("duplicate id `{}` at paths `{}` and `{}`", c1.id, c1.path, c2.path))
                .fix(FixAction::safe(
                    "skill.add.specify_path",
                    "Use --path to specify the exact skill to install.",
                )));
            }
        }
    }

    Ok(filtered)
}

/// Narrow `candidates` to the categories the user wants.
///
/// Returns the skills in those categories and the categories chosen (empty
/// when the repo has none, or when `--path` already narrowed the target and no
/// `--category` was passed — a repo without categories is untouched).
///
/// `requested` is `--category`. Without it, a repo that declares categories
/// asks which to install; where nobody can be asked it refuses and lists them.
fn choose_categories(
    ctx: &Ctx,
    ext: &ExternalRef,
    requested: &[String],
    candidates: Vec<CandidateSkill>,
) -> Result<(Vec<CandidateSkill>, Vec<String>), Failure> {
    let available =
        super::enumerate::all_categories(candidates.iter().map(|c| c.categories.as_slice()));

    let chosen: Vec<String> = if !requested.is_empty() {
        let mut chosen: Vec<String> = Vec::new();
        for name in requested {
            let name = name.trim();
            if !available.iter().any(|a| a == name) {
                return Err(unknown_category(&ext.repo, name, &available));
            }
            if !chosen.iter().any(|c| c == name) {
                chosen.push(name.to_owned());
            }
        }
        chosen
    } else if available.is_empty() || !ext.path.is_empty() {
        return Ok((candidates, Vec::new()));
    } else if !ctx.confirm.is_interactive() {
        return Err(category_required(&ext.repo, &available));
    } else {
        let options: Vec<SelectOption> = available
            .iter()
            .map(|name| {
                let count = candidates
                    .iter()
                    .filter(|c| c.categories.contains(name))
                    .count();
                SelectOption {
                    id: name.clone(),
                    description: Some(format!("{count} skill(s)")),
                    path_if_any: String::new(),
                }
            })
            .collect();
        let prompt = format!("Categories found in {}:", ext.repo);
        let picked = ctx.confirm.select_many(&prompt, &options)?;
        let chosen: Vec<String> = picked
            .iter()
            .filter_map(|&idx| available.get(idx).cloned())
            .collect();
        if chosen.is_empty() {
            return Err(Failure::blocked(
                "skill.add.none_selected",
                "no categories were selected for installation",
            ));
        }
        chosen
    };

    let filtered = candidates
        .into_iter()
        .filter(|c| c.categories.iter().any(|name| chosen.contains(name)))
        .collect();
    Ok((filtered, chosen))
}

fn unknown_category(repo: &str, name: &str, available: &[String]) -> Failure {
    let list = if available.is_empty() {
        "none (the repository declares no categories)".to_owned()
    } else {
        available.join(", ")
    };
    Failure::blocked(
        "skill.add.unknown_category",
        format!("repository `{repo}` has no category `{name}`; available: {list}"),
    )
    .expected(format!("one of the categories in `{repo}`: {list}"))
    .actual(format!("category `{name}`"))
    .fix(FixAction::safe(
        "skill.add.specify_category",
        format!("Pass --category with one of: {list}"),
    ))
}

fn category_required(repo: &str, available: &[String]) -> Failure {
    let list = available.join(", ");
    Failure::blocked(
        "skill.add.category_required",
        format!(
            "repository `{repo}` groups its skills in categories; select at least one by passing --category:\n{}",
            available
                .iter()
                .map(|name| format!("  - {name}"))
                .collect::<Vec<_>>()
                .join("\n")
        ),
    )
    .expected("a --category argument naming the categories to install")
    .actual(format!("found {} categories", available.len()))
    .fix(FixAction::safe(
        "skill.add.specify_category",
        format!("Pass --category <name> (repeatable); available: {list}"),
    ))
}

fn choose_skills<'a>(
    ctx: &Ctx,
    ext_repo: &str,
    filtered: &'a [CandidateSkill],
) -> Result<Vec<&'a CandidateSkill>, Failure> {
    if filtered.len() == 1 {
        return Ok(filtered.first().into_iter().collect());
    }

    let select_options: Vec<SelectOption> = filtered
        .iter()
        .map(|c| SelectOption {
            id: c.id.clone(),
            description: c.description.clone(),
            path_if_any: c.path.clone(),
        })
        .collect();

    let prompt = format!("Multiple skills found in {ext_repo}:");
    let selected_indices = ctx.confirm.select_many(&prompt, &select_options)?;
    if selected_indices.is_empty() {
        return Err(Failure::blocked(
            "skill.add.none_selected",
            "no skills were selected for installation",
        ));
    }

    let mut chosen = Vec::new();
    for &idx in &selected_indices {
        if let Some(c) = filtered.get(idx) {
            chosen.push(c);
        }
    }
    Ok(chosen)
}

/// Split `candidates` into those still to install and those whose id
/// `existing_dir` already finds in a skills root.
fn split_installed(
    candidates: Vec<CandidateSkill>,
    existing_dir: impl Fn(&str) -> Result<Option<Utf8PathBuf>, Failure>,
) -> Result<(Vec<CandidateSkill>, Vec<SkippedSkill>), Failure> {
    let mut installable = Vec::new();
    let mut skipped = Vec::new();
    for candidate in candidates {
        match existing_dir(&candidate.id)? {
            Some(path) => skipped.push(SkippedSkill {
                id: candidate.id,
                path,
            }),
            None => installable.push(candidate),
        }
    }
    Ok((installable, skipped))
}

pub(super) fn install_skill(
    target_root: &Utf8Path,
    ext: &ExternalRef,
    c: &CandidateSkill,
    repos: &[String],
) -> Result<InstalledSkill, Failure> {
    let target_dir = target_root.join(&c.id);
    fs::copy_dir(&c.dir, &target_dir).map_err(|e| {
        Failure::failed(
            "skill.add.copy_failed",
            format!("could not copy skill `{}`: {e}", c.id),
        )
    })?;

    let skill_file = target_dir.join("SKILL.md");
    if fs::exists(&skill_file)? {
        let raw = fs::read_text(&skill_file)?.unwrap_or_default();
        let mut fm = crate::store::skill::parse_frontmatter(&raw)
            .ok()
            .flatten()
            .unwrap_or_else(|| crate::domain::skill::SkillFrontmatter {
                name: c.id.clone(),
                description: c.description.clone(),
                source: None,
                repos: Vec::new(),
            });

        fm.source = Some(ExternalRef {
            repo: ext.repo.clone(),
            path: c.path.clone(),
            git_ref: ext.git_ref.clone(),
            categories: ext.categories.clone(),
        });
        if !repos.is_empty() {
            fm.repos = repos.to_vec();
        }

        let new_raw = frontmatter::replace(&raw, &fm).map_err(|e| {
            Failure::failed(
                "skill.add.frontmatter_error",
                format!("could not serialize frontmatter: {e}"),
            )
        })?;

        fs::write_text(&skill_file, &new_raw).map_err(|e| {
            Failure::failed(
                "skill.add.write_error",
                format!("could not update SKILL.md: {e}"),
            )
        })?;
    }

    let repo_id = RepoName::new(&c.id).map_err(|e| {
        Failure::failed(
            "skill.add.invalid_id",
            format!("invalid skill id `{}`: {e}", c.id),
        )
    })?;

    Ok(InstalledSkill {
        id: repo_id,
        skill_file,
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/action/skill/add.rs"]
mod tests;
