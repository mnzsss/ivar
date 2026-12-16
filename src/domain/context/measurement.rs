//! The cost of a source for a provider. Computed, never written into a file.

/// Which part of a source was measured. A skill is two measurements: the
/// catalog entry that is always loaded and the body that is loaded on use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Whole,
    Catalog,
    Body,
}

impl Part {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Whole => "whole",
            Self::Catalog => "catalog",
            Self::Body => "body",
        }
    }
}

/// Tokens are a range; bytes are canonical.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct TokenRange {
    pub min: u64,
    pub max: u64,
}

impl TokenRange {
    pub const ZERO: Self = Self { min: 0, max: 0 };

    #[must_use]
    pub const fn plus(self, other: Self) -> Self {
        Self {
            min: self.min.saturating_add(other.min),
            max: self.max.saturating_add(other.max),
        }
    }
}
