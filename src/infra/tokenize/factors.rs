//! The versioned table of family factors.
//!
//! A count made with the embedded `o200k_base` encoder is scaled by a factor
//! range to estimate a model family whose own tokenizer is not embedded. Factors
//! are fixed-point thousandths (`1300` is 1.30) so no float enters the contract.
//!
//! Changing any number here, or adding a family, must bump [`FACTORS_VERSION`]:
//! estimates made under different versions are `incomparable`.

use std::fmt;

/// The version of the table below. Every number derived from it names this
/// version, and two numbers made under different versions never compare.
pub const FACTORS_VERSION: u32 = 1;

/// A factor range in thousandths: `min_milli..=max_milli`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Factor {
    pub(super) min_milli: u32,
    pub(super) max_milli: u32,
}

impl Factor {
    /// No scaling: the encoder's own count, used when it is the model's encoder.
    pub(super) const IDENTITY: Self = Self {
        min_milli: 1000,
        max_milli: 1000,
    };

    /// `o200k_base` count × 1.0–1.3 for an OpenAI model whose own encoding is
    /// not embedded. UNCALIBRATED: no samples back this range yet.
    pub(super) const OPENAI_UNEMBEDDED: Self = Self {
        min_milli: 1000,
        max_milli: 1300,
    };

    /// `o200k_base` count × 1.0–1.3 for Anthropic models. UNCALIBRATED: a
    /// maintainer replaces it following `docs/guides/token-calibration.md`.
    pub(super) const ANTHROPIC: Self = Self {
        min_milli: 1000,
        max_milli: 1300,
    };

    /// `o200k_base` count × 1.0–1.5 for Qwen and other local models.
    /// UNCALIBRATED, and deliberately wide: there is no measured factor yet.
    pub(super) const LOCAL: Self = Self {
        min_milli: 1000,
        max_milli: 1500,
    };

    /// The lower bound of `count` scaled by this factor, rounded down.
    pub(super) fn scale_min(self, count: u64) -> u64 {
        count.saturating_mul(u64::from(self.min_milli)) / 1000
    }

    /// The upper bound of `count` scaled by this factor, rounded up.
    pub(super) fn scale_max(self, count: u64) -> u64 {
        count
            .saturating_mul(u64::from(self.max_milli))
            .div_ceil(1000)
    }
}

impl fmt::Display for Factor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", milli(self.min_milli), milli(self.max_milli))
    }
}

fn milli(value: u32) -> String {
    format!("{}.{:02}", value / 1000, (value % 1000) / 10)
}
