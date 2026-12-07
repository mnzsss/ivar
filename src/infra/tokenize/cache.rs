//! An in-memory token cache.

use std::collections::HashMap;

use super::{Basis, Tokens, plan};
use crate::infra::hash;

/// Tokens already counted, keyed by `(sha256 of the content, basis)`.
///
/// The basis is the method, the encoder, the family and the factors version.
/// The method and the factors version alone would not be enough: two models
/// with the same method and version can use different encoders or factor
/// ranges, and must not share an entry. Held in memory for this slice;
/// persisting it in `memory.db` comes with the snapshots work.
#[derive(Debug, Default)]
pub struct TokenCache {
    entries: HashMap<(String, Basis), Tokens>,
    counted: u64,
}

impl TokenCache {
    /// An empty cache.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The tokens of `text` for `model`, counted once per `(content, basis)`.
    pub fn estimate(&mut self, model: &str, text: &str) -> Tokens {
        let plan = plan(model);
        let key = (hash::text(text), plan.basis);
        if let Some(found) = self.entries.get(&key) {
            return found.clone();
        }
        let tokens = plan.count(text);
        self.counted += 1;
        self.entries.insert(key, tokens.clone());
        tokens
    }

    /// How many entries are cached.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether nothing is cached.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// How many times the encoder ran, as opposed to a cache hit.
    #[must_use]
    pub fn counted(&self) -> u64 {
        self.counted
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/infra/tokenize/cache.rs"]
mod tests;
