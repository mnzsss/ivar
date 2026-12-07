//! The cost of a source for a provider. Computed, never written into a file.

use super::source::SourceId;

/// Which part of a source was measured. A skill is two measurements: the
/// catalog entry that is always loaded and the body that is loaded on use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Whole,
    Catalog,
    Body,
}

/// Tokens are a range; bytes are canonical.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TokenRange {
    pub min: u64,
    pub max: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TruncationRisk {
    None,
    Low,
    High,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextMeasurement {
    pub source: SourceId,
    pub provider: String,
    pub part: Part,
    pub bytes: u64,
    pub tokens: TokenRange,
    pub truncation_risk: TruncationRisk,
}
