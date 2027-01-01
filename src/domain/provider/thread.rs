//! The identity of a T3 Code thread.

use std::fmt;

use serde::{Deserialize, Serialize};

const MAX_LEN: usize = 128;

/// A T3 Code thread id, as T3 exports it in `T3CODE_THREAD_ID`.
///
/// The format belongs to T3 Code, so it is not required to be a UUID. It is
/// only ever compared and printed.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct T3ThreadId(String);

impl T3ThreadId {
    /// Validates `value` as 1 to 128 characters of `[A-Za-z0-9._:-]`.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidT3ThreadId`] for anything else.
    pub fn new(value: impl Into<String>) -> Result<Self, InvalidT3ThreadId> {
        let value = value.into();
        let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-');
        if value.is_empty() || value.len() > MAX_LEN || !value.chars().all(allowed) {
            return Err(InvalidT3ThreadId(value));
        }
        Ok(Self(value))
    }
}

impl fmt::Display for T3ThreadId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for T3ThreadId {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        Self::new(raw).map_err(serde::de::Error::custom)
    }
}

/// A value that cannot be a T3 thread id.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("`{0}` is not a T3 thread id")]
pub struct InvalidT3ThreadId(pub String);
