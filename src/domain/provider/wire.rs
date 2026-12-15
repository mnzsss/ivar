//! [`Provider`]'s wire string: parsing, serde, and the refusal of an unknown id.

use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::Provider;
use crate::error::{Failure, FixAction};

/// The comma-separated list of valid ids, for error messages. Kept in sync
/// with `Provider::SELECTABLE` by eye.
const VALID_IDS: &str = "claude-code, opencode, omp, codex, t3";

impl FromStr for Provider {
    type Err = InvalidProvider;

    /// Parses the wire string produced by [`Self::id`]. Used by `clap` for
    /// `--provider`, and shares its error (and therefore its message and fix
    /// action) with [`Deserialize`].
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::SELECTABLE
            .into_iter()
            .find(|provider| provider.id() == value)
            .ok_or_else(|| InvalidProvider::UnknownId {
                given: value.to_owned(),
            })
    }
}

impl Serialize for Provider {
    /// As [`Self::id`] — the wire string, never the variant name.
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.id())
    }
}

impl<'de> Deserialize<'de> for Provider {
    /// Routes through [`FromStr`], so a hand-edited `ivar.json` with an unknown
    /// id fails with the same clear, options-naming error `--provider` would
    /// give.
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        raw.parse().map_err(serde::de::Error::custom)
    }
}

/// Why a provider id was refused. There is exactly one way: it does not name
/// one of the closed set.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InvalidProvider {
    /// The id did not match [`Provider::id`] for any variant.
    #[error("unknown provider id `{given}`; valid ids are: {VALID_IDS}")]
    UnknownId {
        /// The id that was rejected.
        given: String,
    },
}

impl InvalidProvider {
    /// Stable, machine-matchable identifier for [`Failure::code`].
    const fn code(&self) -> &'static str {
        match self {
            Self::UnknownId { .. } => "provider.unknown_id",
        }
    }

    /// The specific way out — naming the valid options, per this house's error
    /// model.
    fn fix_action(&self) -> FixAction {
        match self {
            Self::UnknownId { .. } => FixAction::safe(
                "provider.use_valid_id",
                format!("Use one of the valid provider ids: {VALID_IDS}."),
            ),
        }
    }
}

impl From<InvalidProvider> for Failure {
    fn from(error: InvalidProvider) -> Self {
        Failure::blocked(error.code(), error.to_string()).fix(error.fix_action())
    }
}
