//! Putting a downloaded skill into a skills root.
//!
//! The skill is put together in `.ivar/skills-staging/` and moved into place
//! in one step. Whatever goes wrong before that move (a link out of the
//! repository, a header that cannot be written, a full disk) leaves the
//! version that was installed as it was.

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::name::RepoName;
use crate::domain::skill::{ExternalRef, SkillFrontmatter};
use crate::error::Failure;
use crate::infra::{frontmatter, fs};
use crate::store::layout::Layout;
use crate::store::skill::parse_frontmatter;

/// A skill inside a downloaded repository, and what its header becomes.
#[derive(Debug, Clone, Copy)]
pub(super) struct Downloaded<'a> {
    pub id: &'a RepoName,
    /// The root of the downloaded repository: nothing outside it is copied.
    pub repo_root: &'a Utf8Path,
    /// The skill's folder, inside `repo_root`.
    pub dir: &'a Utf8Path,
    /// For a `SKILL.md` whose header cannot be read.
    pub description: Option<&'a str>,
    pub source: &'a ExternalRef,
    /// The repos the skill is scoped to; `None` keeps what its header says.
    pub repos: Option<&'a [String]>,
}

/// The id a downloaded skill would get, when it can be a folder name.
pub(super) fn valid_id(id: &str) -> Result<RepoName, Failure> {
    RepoName::new(id).map_err(|e| {
        Failure::failed(
            "skill.add.invalid_id",
            format!("invalid skill id `{id}`: {e}"),
        )
    })
}

/// Install `skill` into `root`, replacing the version that is there, and
/// return the path of its `SKILL.md`.
pub(super) fn install(
    layout: &Layout,
    root: &Utf8Path,
    skill: &Downloaded<'_>,
) -> Result<Utf8PathBuf, Failure> {
    let staging = fs::TempDir::new_in(&layout.skills_staging())?;
    let staged = staging.path().join(skill.id.as_str());
    fs::copy_dir_within(skill.dir, &staged, skill.repo_root).map_err(|e| {
        Failure::failed(
            "skill.add.copy_failed",
            format!("could not copy skill `{}`: {e}", skill.id),
        )
    })?;

    let skill_file = staged.join("SKILL.md");
    let raw = fs::read_text(&skill_file)?.ok_or_else(|| {
        Failure::failed(
            "skill.missing_file",
            format!("the folder of skill `{}` has no SKILL.md", skill.id),
        )
    })?;
    let mut header = parse_frontmatter(&raw)
        .ok()
        .flatten()
        .unwrap_or_else(|| SkillFrontmatter {
            name: skill.id.to_string(),
            description: skill.description.map(str::to_owned),
            ..SkillFrontmatter::default()
        });
    header.source = Some(skill.source.clone());
    if let Some(repos) = skill.repos {
        header.repos = repos.to_vec();
    }
    let text = frontmatter::replace(&raw, &header).map_err(|e| {
        Failure::failed(
            "skill.add.frontmatter_error",
            format!("could not serialize frontmatter: {e}"),
        )
    })?;
    fs::write_text(&skill_file, &text)?;

    let target = root.join(skill.id.as_str());
    fs::swap_into_place(&staged, &target)?;
    Ok(target.join("SKILL.md"))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/skill/install.rs"]
mod tests;
