//! Skill installation state — the lockfile that records what is installed.
//!
//! This module owns the on-disk persistence for the sync planner's recorded
//! state. It is a thin wrapper around [`infra::json`], providing typed read /
//! write paths for each skills root's own `state.json`.
//!
//! # Contract
//!
//! - `read(hall_root, root)` — absent is `Ok(None)`; present-but-unparseable
//!   is an error.
//! - `write(hall_root, root, &state)` — canonical JSON, atomic, idempotent.
//! - Each root keeps its own state file beside its skills:
//!   `.ivar/skills/state.json` is committed with the skills it describes, and
//!   `.ivar/skills-local/state.json` is gitignored with its own. Splitting
//!   them is what keeps a personal skill's id out of the repository — see
//!   [`state_path`].
//!
//! SKILL.md parsing also lives here rather than in `domain::skill` — it needs
//! `infra::frontmatter` and `infra::fs`, and `domain` may not import `infra`.
//! The pure construction stays in the domain; the I/O wrapper is this module's.

use std::collections::BTreeSet;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

use crate::domain::name::RepoName;
use crate::domain::provider::Provider;
use crate::domain::skill::{ExternalRef, Skill, SkillFrontmatter, SkillRoot};
use crate::domain::skill_sync::{State, TargetId};
use crate::error::{Failure, FixAction};
use crate::infra::frontmatter::{self, FrontmatterError};
use crate::infra::json;

/// Everything that can go wrong reading or writing the skill lockfile.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The underlying JSON operation failed (serialisation, parse, or I/O).
    #[error(transparent)]
    Json(#[from] json::Error),

    /// The filesystem would not answer a question this module had to ask it.
    #[error(transparent)]
    Fs(#[from] crate::infra::fs::Error),
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Json(source) => source.into(),
            Error::Fs(source) => source.into(),
        }
    }
}

/// Parse frontmatter from a SKILL.md file.
///
/// Extracts `name`, `description`, and optional `source` fields. Returns
/// `Ok(None)` when there is no frontmatter or the frontmatter has no `name`.
/// Returns `Err` only on malformed YAML or structural issues.
///
/// # Errors
///
/// Returns [`Failure`] if the frontmatter fence is unterminated, the
/// YAML is malformed, or `name` is missing or empty.
pub fn parse_frontmatter(content: &str) -> Result<Option<SkillFrontmatter>, Failure> {
    let split = frontmatter::split(content)?;
    let block = split.frontmatter.unwrap_or_default();

    if block.is_empty() {
        return Ok(None);
    }

    let fm: SkillFrontmatter = serde_saphyr::from_str(block)
        .map_err(|e| Failure::failed("skill.parse_error", format!("malformed frontmatter: {e}")))?;

    // Require `name` — a skill without a name is not usable.
    if fm.name.trim().is_empty() {
        return Err(Failure::blocked(
            "skill.missing_name",
            "SKILL.md frontmatter must include a non-empty `name` field",
        )
        .expected("a `name` field in frontmatter")
        .actual("no `name` field found"));
    }

    Ok(Some(fm))
}

/// What an install writes into the header of a skill somebody else wrote.
#[derive(Debug, Clone, Copy)]
pub struct Stamp<'a> {
    /// The name and description for a header that lacks them, or that cannot
    /// be read.
    pub name: &'a str,
    pub description: Option<&'a str>,
    /// Where the skill comes from.
    pub source: &'a ExternalRef,
    /// The repos it is scoped to; `None` keeps what the header says.
    pub repos: Option<&'a [String]>,
}

/// Write `stamp` into the header of `raw`, the text of a `SKILL.md`.
///
/// Only `source` and `repos` change: `license`, `allowed-tools` and any other
/// field stay as the author wrote them, in quotes when they are not YAML
/// without.
///
/// # Errors
///
/// Returns [`FrontmatterError`] if the new header cannot be written.
pub fn stamp(raw: &str, stamp: &Stamp<'_>) -> Result<String, FrontmatterError> {
    let raw = &frontmatter::repaired(raw);
    let readable = |text: &String| matches!(parse_frontmatter(text), Ok(Some(_)));
    let kept = with_origin(raw, stamp).ok();
    let named = kept.as_ref().and_then(|text| with_name(text, stamp).ok());
    if let Some(text) = [kept, named].into_iter().flatten().find(readable) {
        return Ok(text);
    }
    frontmatter::replace(
        raw,
        &SkillFrontmatter {
            name: stamp.name.to_owned(),
            description: stamp.description.map(str::to_owned),
            source: Some(stamp.source.clone()),
            repos: stamp.repos.unwrap_or_default().to_vec(),
        },
    )
}

/// `raw` with the name of `stamp`, and its description when `raw` has none.
fn with_name(raw: &str, stamp: &Stamp<'_>) -> Result<String, FrontmatterError> {
    let text = frontmatter::set_key(raw, "name", &stamp.name)?;
    match (stamp.description, parse_frontmatter(&text)) {
        (Some(description), Ok(Some(header))) if header.description.is_none() => {
            frontmatter::set_key(&text, "description", &description)
        }
        _ => Ok(text),
    }
}

/// `raw` with the `source` and `repos` of `stamp`.
fn with_origin(raw: &str, stamp: &Stamp<'_>) -> Result<String, FrontmatterError> {
    let text = frontmatter::set_key(raw, "source", stamp.source)?;
    match stamp.repos {
        None => Ok(text),
        Some([]) => frontmatter::remove_key(&text, "repos"),
        Some(repos) => frontmatter::set_key(&text, "repos", &repos),
    }
}

/// Parse a single SKILL.md and return a [`Skill`] if it is well-formed.
///
/// This is the full pipeline: read frontmatter → validate → construct.
/// Returns `Ok(None)` when the file has no frontmatter or no `name`,
/// and `Err` on hard failures (unparseable YAML, bad directory name).
///
/// # Errors
///
/// Returns [`Failure`] if the directory name is invalid, `SKILL.md`
/// is missing or unreadable, or its frontmatter is malformed.
pub fn parse_skill(dir: camino::Utf8PathBuf, root: SkillRoot) -> Result<Option<Skill>, Failure> {
    let id = dir.file_name().ok_or_else(|| {
        Failure::blocked("skill.bad_dir", format!("directory has no name: {dir}"))
    })?;

    let id: RepoName = RepoName::new(id).map_err(|_e| {
        Failure::blocked(
            "skill.invalid_id",
            format!("invalid skill directory name: {id}"),
        )
        .fix(FixAction::safe(
            "skill.rename_dir",
            "Rename the directory to a valid single path segment.",
        ))
    })?;

    let Some(raw) = crate::infra::fs::read_text(&dir.join("SKILL.md")).map_err(|e| {
        Failure::failed(
            "skill.read_error",
            format!("could not read SKILL.md in {dir}: {e}"),
        )
    })?
    else {
        return Err(Failure::failed(
            "skill.missing_file",
            format!("SKILL.md not found in {dir}"),
        ));
    };

    let Some(fm) = parse_frontmatter(&raw)? else {
        return Ok(None);
    };

    Ok(Some(Skill::from_frontmatter(id, dir, fm, root)))
}

/// The directory a root's skills and its state file live in.
fn root_dir(hall_root: &camino::Utf8Path, root: SkillRoot) -> camino::Utf8PathBuf {
    let name = match root {
        SkillRoot::Hall => "skills",
        SkillRoot::Local => "skills-local",
    };
    hall_root.join(".ivar").join(name)
}

/// Where a root records what it has installed.
///
/// Each root keeps its own lockfile. That is not tidiness: the hall's
/// `.gitignore` un-ignores `.ivar/skills/`, so anything written there is
/// committed. A personal skill's id, path and hash must never land in a
/// committed file, and a second state file is the only way that holds
/// structurally rather than by remembering to filter.
#[must_use]
pub fn state_path(hall_root: &camino::Utf8Path, root: SkillRoot) -> camino::Utf8PathBuf {
    root_dir(hall_root, root).join("state.json")
}

/// Read one root's installation state.
///
/// Returns `Ok(None)` when the state file does not exist yet — the normal case
/// for a fresh hall, and for every hall with no personal skills. A
/// present-but-unparseable file is a hard error.
///
/// # Errors
///
/// Returns [`Error`] if the file exists but cannot be read or
/// parsed.
pub fn read(hall_root: &camino::Utf8Path, root: SkillRoot) -> Result<Option<State>, Error> {
    let state_file = state_path(hall_root, root);
    if !crate::infra::fs::exists(&state_file)? {
        return Ok(None);
    }
    Ok(json::read(&state_file)?)
}

/// Write `state` to one root's lockfile atomically.
///
/// Uses canonical JSON (sorted keys, two-space indent, trailing newline).
/// Creates the parent directory if it does not exist.
///
/// # Errors
///
/// Returns [`Error`] if the parent directory cannot be created or the
/// file cannot be serialized/written.
pub fn write(hall_root: &camino::Utf8Path, root: SkillRoot, state: &State) -> Result<(), Error> {
    let dir = root_dir(hall_root, root);
    crate::infra::fs::ensure_dir(&dir)?;
    json::write_canonical(&dir.join("state.json"), state)?;
    Ok(())
}

/// Skills the user turned off, from either root. Personal by design: it
/// lives in the gitignored local root, so disabling a hall skill never
/// changes a teammate's setup.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DisabledSkills {
    /// The ids of the disabled skills.
    #[serde(default)]
    pub disabled: BTreeSet<String>,
}

/// Where the personal list of disabled skills lives.
#[must_use]
pub fn disabled_path(hall_root: &Utf8Path) -> Utf8PathBuf {
    root_dir(hall_root, SkillRoot::Local).join("disabled.json")
}

/// Read the disabled skills; an absent file means none are disabled.
///
/// # Errors
///
/// Returns [`Error`] if the file exists but cannot be read or parsed.
pub fn read_disabled(hall_root: &Utf8Path) -> Result<DisabledSkills, Error> {
    Ok(json::read(&disabled_path(hall_root))?.unwrap_or_default())
}

/// Write the disabled skills; an empty set removes the file.
///
/// # Errors
///
/// Returns [`Error`] if the file cannot be written or removed.
pub fn write_disabled(hall_root: &Utf8Path, value: &DisabledSkills) -> Result<(), Error> {
    let path = disabled_path(hall_root);
    if value.disabled.is_empty() {
        crate::infra::fs::remove_path(&path)?;
        return Ok(());
    }
    crate::infra::fs::ensure_dir(&root_dir(hall_root, SkillRoot::Local))?;
    json::write_canonical(&path, value)?;
    Ok(())
}

/// Build a target path for a given skill and provider.
///
/// Authored skills → `<provider skills dir>/<id>` (e.g. `.claude/skills/my-skill`).
/// External skills use the same pattern — the renderer decides whether to
/// symlink or copy.
pub fn target_path(provider: TargetId, skill_id: &str) -> Utf8PathBuf {
    Utf8PathBuf::from(provider_skills_dir(provider)).join(skill_id)
}

/// The harness-specific skills directory, hall-relative. Codex scans
/// `.agents/skills`, not a skills dir under its config dir.
fn provider_skills_dir(provider: TargetId) -> &'static str {
    match provider {
        TargetId::Claude => ".claude/skills",
        TargetId::OpenCode => ".opencode/skills",
        TargetId::Omp => ".omp/skills",
        TargetId::Codex => Provider::CODEX_SKILLS_DIR,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/store/skill.rs"]
mod tests;

#[cfg(test)]
#[path = "../../tests/unit/store/skill_stamp.rs"]
mod stamp_tests;
