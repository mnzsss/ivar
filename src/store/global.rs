//! What the global skills keep on disk: the choices of this machine, and the
//! skills of the global repository. [`GlobalLayout`] says where.

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};

use crate::domain::global::{CONFIG_VERSION, GlobalConfig, GlobalSkill, is_github_repo};
use crate::domain::name::RepoName;
use crate::domain::skill::{ExternalRef, Source};
use crate::error::Failure;
use crate::infra::frontmatter::Quoted;
use crate::infra::fs;
use crate::infra::git_url::hide_credentials;

use super::layout::GlobalLayout;
use super::skill::parse_frontmatter;
use super::versioned::{self, Policy, Store};

#[derive(serde::Serialize)]
struct PointerSource<'a> {
    repo: &'a str,
    path: &'a str,
    #[serde(rename = "ref")]
    git_ref: &'a str,
    sha: Quoted<'a>,
    #[serde(skip_serializing_if = "slice_is_empty")]
    categories: &'a [String],
}

#[derive(serde::Serialize)]
struct Pointer<'a> {
    name: &'a str,
    description: String,
    source: PointerSource<'a>,
}

fn slice_is_empty(value: &&[String]) -> bool {
    value.is_empty()
}

/// Render the single-header skill that pins a downloaded global skill.
///
/// # Errors
///
/// Returns [`crate::infra::frontmatter::FrontmatterError`] if the pointer
/// cannot be serialized.
pub fn pointer(
    id: &str,
    source: &ExternalRef,
) -> Result<String, crate::infra::frontmatter::FrontmatterError> {
    crate::infra::frontmatter::replace(
        "",
        &Pointer {
            name: id,
            description: format!("External skill from {}", source.repo),
            source: PointerSource {
                repo: &source.repo,
                path: &source.path,
                git_ref: &source.git_ref,
                sha: Quoted(source.sha.as_deref().unwrap_or_default()),
                categories: &source.categories,
            },
        },
    )
}

/// Replace only the source block of a global pointer.
///
/// # Errors
///
/// Returns [`FrontmatterError`](crate::infra::frontmatter::FrontmatterError) if the header cannot be rewritten.
pub fn repin(
    text: &str,
    source: &ExternalRef,
) -> Result<String, crate::infra::frontmatter::FrontmatterError> {
    crate::infra::frontmatter::set_key(
        text,
        "source",
        &PointerSource {
            repo: &source.repo,
            path: &source.path,
            git_ref: &source.git_ref,
            sha: Quoted(source.sha.as_deref().unwrap_or_default()),
            categories: &source.categories,
        },
    )
}

fn config(path: Utf8PathBuf) -> Store<GlobalConfig> {
    Store::new(path, Vec::new(), CONFIG_VERSION, Policy::Local)
}

/// The choices of this machine; `None` when global skills were never used on it.
///
/// # Errors
///
/// Returns [`versioned::Error`] if the file cannot be read or a newer ivar
/// wrote it.
pub fn read_config(layout: &GlobalLayout) -> Result<Option<GlobalConfig>, versioned::Error> {
    match config(layout.config()).read()? {
        Some(value) => Ok(Some(value)),
        None => config(layout.root().join("config.json")).read_only(),
    }
}

/// Record the choices of this machine.
///
/// # Errors
///
/// Returns [`versioned::Error`] if the file cannot be written or a newer ivar
/// wrote the one that is there.
pub fn write_config(layout: &GlobalLayout, value: &GlobalConfig) -> Result<(), versioned::Error> {
    let current = config(layout.config());
    if current.inspect()?.is_none() {
        config(layout.root().join("config.json")).read_only()?;
    }
    current.write(value)
}

/// What `skills/` of the global repository holds.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct GlobalSkills {
    pub skills: Vec<GlobalSkill>,
    /// The folders that are not a skill any command can use, with the reason.
    pub unreadable: Vec<(String, String)>,
}

impl GlobalSkills {
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&GlobalSkill> {
        self.skills.iter().find(|skill| skill.id.as_str() == id)
    }

    /// Whether `id` is exactly the name of a skill, one that cannot be read
    /// included. The disk is not asked: it would take `Notes` for `notes`, or
    /// `..` for a folder.
    #[must_use]
    pub fn has(&self, id: &str) -> bool {
        self.get(id).is_some() || self.unreadable.iter().any(|(name, _)| name == id)
    }
}

/// Read every skill in `dir`, sorted by id.
///
/// Files, and folders whose name starts with `.`, are not meant as skills and
/// are passed over.
///
/// # Errors
///
/// Returns [`Failure`] if `dir` cannot be listed. One bad skill is not an
/// error: it is in [`GlobalSkills::unreadable`].
pub fn read_skills(dir: &Utf8Path) -> Result<GlobalSkills, Failure> {
    let mut found = GlobalSkills::default();
    // A link to nowhere is not "no skills": whoever plans from that answer
    // would remove every installed one.
    if fs::read_symlink(dir)? == fs::SymlinkTarget::Absent {
        return Ok(found);
    }
    if !fs::is_real_dir(dir)? {
        // A repository can hold a link, and this one would let it name any
        // folder of the machine as its skills.
        return Err(Failure::blocked(
            "skill.global.not_a_folder",
            format!("`{dir}` is not a real folder"),
        ));
    }
    for entry in fs::read_dir(dir)? {
        let name = entry.file_name().unwrap_or_default();
        // A link that leads to itself cannot be looked at. It is no file, and
        // `read_skill` says what is wrong with it.
        if name.starts_with('.') || fs::is_file(&entry).unwrap_or(false) {
            continue;
        }
        match read_skill(&entry) {
            Ok(skill) => found.skills.push(skill),
            Err(reason) => found.unreadable.push((name.to_owned(), reason)),
        }
    }
    Ok(found)
}

/// The reason an I/O error gives, with the cause the system reported.
fn cause(error: fs::Error) -> String {
    Failure::from(error).what
}

/// The skill in `dir`, or why there is none.
fn read_skill(dir: &Utf8Path) -> Result<GlobalSkill, String> {
    if !fs::is_real_dir(dir).map_err(cause)? {
        return Err("it is a link, not a folder".to_owned());
    }
    let id = RepoName::new(dir.file_name().unwrap_or_default()).map_err(|e| e.to_string())?;
    let file = dir.join("SKILL.md");
    // A link could name any file of the machine, also one that never ends.
    if let (Ok(real), Ok(dir)) = (fs::canonicalize(&file), fs::canonicalize(dir))
        && !real.starts_with(dir)
    {
        return Err("its SKILL.md is a link to a file outside the skill".to_owned());
    }
    let text = fs::read_text(&file)
        .map_err(cause)?
        .ok_or("it has no SKILL.md")?;
    let header = parse_frontmatter(&text)
        .map_err(|failure| failure.what)?
        .ok_or("its SKILL.md has no header")?;
    if let Some(problem) = header.source.as_ref().and_then(address_problem) {
        return Err(problem);
    }
    Ok(GlobalSkill {
        id,
        description: header.description,
        source: header.source.map_or(Source::Authored, Source::External),
    })
}

/// Why no skill can come from `source`, if so. Whoever can push to the
/// repository writes it, and it becomes part of an address on GitHub.
pub(super) fn address_problem(source: &ExternalRef) -> Option<String> {
    let ExternalRef {
        repo,
        path,
        git_ref,
        ..
    } = source;
    if !is_github_repo(repo) {
        return Some(format!("`{}` is not `owner/repo`", hide_credentials(repo)));
    }
    let goes_down = |part| matches!(part, Utf8Component::Normal(_) | Utf8Component::CurDir);
    if !Utf8Path::new(path).components().all(goes_down) {
        return Some(format!("`{path}` is not a folder of `{repo}`"));
    }
    // Git allows `..` in no name, and in an address it leads to another one.
    git_ref
        .contains("..")
        .then(|| format!("`{git_ref}` is not a branch, a tag or a commit"))
}

#[cfg(test)]
#[path = "../../tests/unit/store/global.rs"]
mod tests;
