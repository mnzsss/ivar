//! The portable v1 harness profile and its literal value constraints.

use std::collections::BTreeSet;

pub(crate) mod block;
pub(crate) mod settings;
pub(crate) mod validation;

use serde::{Deserialize, Deserializer, Serialize};

use super::{name::RepoName, sanitize::find_secrets};

pub(crate) const MANIFEST_LIMIT: usize = 64 * 1024;
pub(crate) const BLOB_LIMIT: usize = 128 * 1024;
pub(crate) const MANIFEST_PATH: &str = "profile/manifest.json";

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Instructions {
    Common,
    Claude,
    Codex,
}

impl Instructions {
    pub(crate) const fn path(self) -> &'static str {
        match self {
            Self::Common => "profile/common.md",
            Self::Claude => "profile/claude.md",
            Self::Codex => "profile/codex.md",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionStart {
    Claude,
    Codex,
}

impl SessionStart {
    pub(crate) const fn path(self) -> &'static str {
        match self {
            Self::Claude => "profile/hooks/claude-session-start.sh",
            Self::Codex => "profile/hooks/codex-session-start.sh",
        }
    }
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderSettings {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub model: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub claude: Option<ProviderSettings>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub codex: Option<ProviderSettings>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileManifest {
    pub version: u32,
    #[serde(default)]
    pub instructions: Vec<Instructions>,
    #[serde(default)]
    pub skills: Vec<RepoName>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub session_start: Vec<SessionStart>,
}

impl Default for ProfileManifest {
    fn default() -> Self {
        Self {
            version: 1,
            instructions: Vec::new(),
            skills: Vec::new(),
            settings: Settings::default(),
            session_start: Vec::new(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ManifestError {
    #[error("invalid manifest format")]
    Format,
    #[error("manifest exceeds 64 KiB")]
    Size,
    #[error("unsupported manifest version")]
    Version,
    #[error("duplicate asset selection")]
    Duplicate,
    #[error("invalid {0} model literal")]
    Model(&'static str),
    #[error("secret marker in manifest")]
    Secret,
}

/// Read and validate a v1 portable manifest.
///
/// # Errors
///
/// Returns a sanitized diagnostic for malformed or non-portable values.
pub fn parse_manifest(bytes: &[u8]) -> Result<ProfileManifest, ManifestError> {
    if bytes.len() > MANIFEST_LIMIT {
        return Err(ManifestError::Size);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ManifestError::Format)?;
    if !find_secrets(text).is_empty() {
        return Err(ManifestError::Secret);
    }
    let manifest: ProfileManifest =
        serde_json::from_str(text).map_err(|_| ManifestError::Format)?;
    if manifest.version != 1 {
        return Err(ManifestError::Version);
    }
    if duplicates(&manifest.instructions)
        || duplicates(&manifest.skills)
        || duplicates(&manifest.session_start)
    {
        return Err(ManifestError::Duplicate);
    }
    if manifest
        .skills
        .iter()
        .any(|id| !find_secrets(id.as_str()).is_empty())
    {
        return Err(ManifestError::Secret);
    }
    for (provider, settings) in [
        ("claude", &manifest.settings.claude),
        ("codex", &manifest.settings.codex),
    ] {
        if let Some(model) = settings.as_ref().and_then(|value| value.model.as_deref())
            && !valid_model(model)
        {
            return Err(ManifestError::Model(provider));
        }
    }
    Ok(manifest)
}

fn duplicates<T: Ord>(values: &[T]) -> bool {
    values.iter().collect::<BTreeSet<_>>().len() != values.len()
}

pub(crate) fn valid_model(model: &str) -> bool {
    !model.is_empty()
        && !model.starts_with(['/', '\\'])
        && !model
            .as_bytes()
            .get(1..3)
            .is_some_and(|prefix| matches!(prefix, b":/" | b":\\"))
        && !model.contains(|c: char| c.is_whitespace() || c.is_control() || c == '`')
        && !model.split('$').skip(1).any(|part| {
            part.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '{' | '('))
        })
        && find_secrets(model).is_empty()
}

#[cfg(test)]
#[path = "../../tests/unit/domain/harness_profile.rs"]
mod tests;
