//! Offline token estimation.
//!
//! A count is exact only when the model's own encoding is embedded in the
//! binary; otherwise it is a range scaled from an embedded encoder. Either way
//! the number carries its method, its encoder and its factors version, and an
//! estimate is never presented as an observed count. Nothing here reads the
//! network or a cache directory: the vocabularies are compiled in.
//!
//! # Contract
//!
//! - [`estimate`] counts `text` for `model` and returns [`Tokens`]: always a
//!   `{min, max}` range, the [`Method`], the [`Encoder`], the [`Family`] and the
//!   [`FACTORS_VERSION`]. Bytes stay the canonical unit and ride along in
//!   [`Tokens::bytes`].
//! - [`Tokens::compare`] refuses to compare numbers made with a different
//!   method, encoder, family or factors version: they are
//!   [`Comparison::Incomparable`].
//! - Counts are reused across runs from the context snapshots in `memory.db`,
//!   by content hash and [`Basis::key`].
//!
//! # Families
//!
//! | Family    | Encoder       | Method                                   | Factor     |
//! |-----------|---------------|------------------------------------------|------------|
//! | OpenAI    | the model's   | `exact` when that encoding is embedded   | 1.00       |
//! | OpenAI    | `o200k_base`  | `estimate` when it is not embedded       | 1.00-1.30  |
//! | Anthropic | `o200k_base`  | `estimate`                               | 1.00-1.30  |
//! | Local     | `o200k_base`  | `estimate`                               | 1.00-1.50  |
//!
//! Every factor other than 1.00 is uncalibrated. See
//! `docs/guides/token-calibration.md` and ADR-0015.

mod factors;

use std::cmp::Ordering;
use std::fmt;

use tiktoken_rs::tokenizer::{Tokenizer, get_tokenizer};

pub use factors::{FACTORS_VERSION, Factor};

/// How a number was obtained.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Method {
    /// Counted with the model's own encoding.
    Exact,
    /// Scaled from an embedded encoder by an uncalibrated factor range.
    Estimate,
}

impl Method {
    /// The name shown next to every number.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exact => "exact",
            Self::Estimate => "estimate",
        }
    }
}

/// An embedded vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Encoder {
    O200kBase,
    Cl100kBase,
}

impl Encoder {
    /// The encoder's name, as tiktoken spells it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::O200kBase => "o200k_base",
            Self::Cl100kBase => "cl100k_base",
        }
    }

    fn count(self, text: &str) -> u64 {
        let bpe = match self {
            Self::O200kBase => tiktoken_rs::o200k_base_singleton(),
            Self::Cl100kBase => tiktoken_rs::cl100k_base_singleton(),
        };
        u64::try_from(bpe.encode_ordinary(text).len()).unwrap_or(u64::MAX)
    }
}

/// The model family a name belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Family {
    OpenAi,
    Anthropic,
    /// Qwen and every other model ivar has no family for.
    Local,
}

impl Family {
    /// The label printed next to a family's numbers.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Local => "local",
        }
    }
}

/// What two numbers must share to be compared.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Basis {
    pub method: Method,
    pub encoder: Encoder,
    pub family: Family,
    pub factors_version: u32,
}

impl Basis {
    /// The stable spelling stored next to a count.
    #[must_use]
    pub fn key(self) -> String {
        format!(
            "{}:{}:{}:v{}",
            self.method.as_str(),
            self.encoder.name(),
            self.family.as_str(),
            self.factors_version
        )
    }
}

/// A token count: always a range, and always with its provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tokens {
    pub min: u64,
    pub max: u64,
    /// The content's size in bytes, the canonical unit.
    pub bytes: u64,
    pub basis: Basis,
    pub factor: Factor,
}

/// The outcome of comparing two [`Tokens`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    /// Made with a different method, encoder, family or factors version.
    Incomparable,
    /// The first range lies wholly below the second.
    Less,
    /// The first range lies wholly above the second.
    Greater,
    /// The ranges overlap, so neither is known to be larger.
    Overlapping,
}

impl Tokens {
    /// Compares two numbers, or says they are [`Comparison::Incomparable`].
    #[must_use]
    pub fn compare(&self, other: &Self) -> Comparison {
        if self.basis != other.basis {
            return Comparison::Incomparable;
        }
        match (self.max.cmp(&other.min), self.min.cmp(&other.max)) {
            (Ordering::Less, _) => Comparison::Less,
            (_, Ordering::Greater) => Comparison::Greater,
            _ => Comparison::Overlapping,
        }
    }
}

impl fmt::Display for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Basis {
            method,
            encoder,
            factors_version,
            ..
        } = self.basis;
        match method {
            Method::Exact => write!(
                f,
                "{} tokens (exact; {}; factors v{factors_version})",
                self.min,
                encoder.name()
            ),
            Method::Estimate => write!(
                f,
                "{}-{} tokens (estimate; {} x {}, uncalibrated; factors v{factors_version})",
                self.min,
                self.max,
                encoder.name(),
                self.factor
            ),
        }
    }
}

/// How a model is counted.
pub(crate) struct Plan {
    pub(crate) basis: Basis,
    factor: Factor,
}

impl Plan {
    fn new(family: Family, encoder: Encoder, method: Method, factor: Factor) -> Self {
        Self {
            basis: Basis {
                method,
                encoder,
                family,
                factors_version: FACTORS_VERSION,
            },
            factor,
        }
    }

    /// An `o200k_base` count scaled by an uncalibrated range.
    fn scaled(family: Family, factor: Factor) -> Self {
        Self::new(family, Encoder::O200kBase, Method::Estimate, factor)
    }

    /// A count with the model's own embedded encoder.
    fn exact(encoder: Encoder) -> Self {
        Self::new(Family::OpenAi, encoder, Method::Exact, Factor::IDENTITY)
    }

    pub(crate) fn count(&self, text: &str) -> Tokens {
        let count = self.basis.encoder.count(text);
        self.with_range(
            self.factor.scale_min(count),
            self.factor.scale_max(count),
            text,
        )
    }

    /// `text` with a range already counted on this basis.
    pub(crate) fn with_range(&self, min: u64, max: u64, text: &str) -> Tokens {
        Tokens {
            min,
            max,
            bytes: u64::try_from(text.len()).unwrap_or(u64::MAX),
            basis: self.basis,
            factor: self.factor,
        }
    }
}

/// Resolves how `model` is counted. Never fails: a name with no family is a
/// local model, and an OpenAI name with no embedded encoding is an estimate.
pub(crate) fn plan(model: &str) -> Plan {
    let name = model.rsplit('/').next().unwrap_or(model).to_lowercase();
    if name.starts_with("claude") {
        return Plan::scaled(Family::Anthropic, Factor::ANTHROPIC);
    }
    match get_tokenizer(&name) {
        Some(Tokenizer::O200kBase) => Plan::exact(Encoder::O200kBase),
        Some(Tokenizer::Cl100kBase) => Plan::exact(Encoder::Cl100kBase),
        Some(_) => Plan::scaled(Family::OpenAi, Factor::OPENAI_UNEMBEDDED),
        None if is_openai_name(&name) => Plan::scaled(Family::OpenAi, Factor::OPENAI_UNEMBEDDED),
        None => Plan::scaled(Family::Local, Factor::LOCAL),
    }
}

fn is_openai_name(name: &str) -> bool {
    ["gpt-", "chatgpt", "o1", "o3", "o4"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

/// The raw `o200k_base` count of `text`, before any family factor: the
/// denominator of a calibration ratio.
#[must_use]
pub fn o200k_count(text: &str) -> u64 {
    Encoder::O200kBase.count(text)
}

/// Counts `text` for `model`.
#[must_use]
pub fn estimate(model: &str, text: &str) -> Tokens {
    plan(model).count(text)
}

#[cfg(test)]
#[path = "../../../tests/unit/infra/tokenize/mod.rs"]
mod tests;
