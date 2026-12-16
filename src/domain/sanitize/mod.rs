//! Sanitization of captured events before they reach disk.
//!
//! `Sanitized<Observation>` can only be built by [`Sanitized::sanitize`], so
//! every writer that accepts one is guaranteed a redacted, confined, bounded
//! body.

mod patterns;

use crate::domain::observation::Observation;
use camino::Utf8PathBuf;
use serde_json::{Map, Value};

/// Bounds the regex work on the agent's synchronous path: a body is cut to
/// this many body limits before redaction, so a multi-megabyte tool input
/// costs the same as a small one.
const PRE_REDACTION_FACTOR: usize = 8;

#[derive(Debug)]
pub struct Sanitized<T>(T);

#[derive(Clone)]
pub struct SanitizeContext {
    pub hall_root: Utf8PathBuf,
    pub env_values: Vec<String>,
    pub body_limit: usize,
}

impl SanitizeContext {
    pub const DEFAULT_BODY_LIMIT: usize = 4096;

    #[must_use]
    pub const fn new(hall_root: Utf8PathBuf, env_values: Vec<String>) -> Self {
        Self {
            hall_root,
            env_values,
            body_limit: Self::DEFAULT_BODY_LIMIT,
        }
    }
}

impl std::fmt::Debug for SanitizeContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SanitizeContext")
            .field("hall_root", &self.hall_root)
            .field(
                "env_values",
                &format_args!("[{} redacted]", self.env_values.len()),
            )
            .field("body_limit", &self.body_limit)
            .finish()
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum SanitizeError {
    ResidualSecret,
}

impl Sanitized<Observation> {
    /// # Errors
    ///
    /// [`SanitizeError::ResidualSecret`] when a secret pattern still matches
    /// after redaction; the event is dropped rather than written.
    pub fn sanitize(
        observation: Observation,
        ctx: &SanitizeContext,
    ) -> Result<Self, SanitizeError> {
        sanitize_with(observation, ctx, patterns::redact_secrets)
    }

    #[must_use]
    pub const fn as_observation(&self) -> &Observation {
        &self.0
    }

    #[must_use]
    pub fn into_observation(self) -> Observation {
        self.0
    }
}

fn clean(
    text: &str,
    ctx: &SanitizeContext,
    limit: usize,
    redact: impl Fn(&str) -> String,
) -> Result<String, SanitizeError> {
    let pre_cut = patterns::cut_before_redaction(text, limit.saturating_mul(PRE_REDACTION_FACTOR));
    let input_was_cut = pre_cut.len() < text.len();
    let redacted = redact(pre_cut);
    let confined = patterns::confine_paths(&redacted, &ctx.hall_root);
    let enveloped = patterns::redact_env_values(&confined, &ctx.env_values);
    let bounded = patterns::truncate(&enveloped, limit, input_was_cut);
    if patterns::contains_secret(&bounded) {
        return Err(SanitizeError::ResidualSecret);
    }
    Ok(bounded)
}

fn sanitize_with(
    mut observation: Observation,
    ctx: &SanitizeContext,
    redact: impl Fn(&str) -> String,
) -> Result<Sanitized<Observation>, SanitizeError> {
    observation.body = match serde_json::from_str::<Value>(&observation.body) {
        Ok(Value::Object(object)) => clean_object(object, ctx, &redact)?,
        _ => clean(&observation.body, ctx, ctx.body_limit, redact)?,
    };
    Ok(Sanitized(observation))
}

/// Smallest a string is shrunk to when a body must fit its limit.
const MIN_LEAF_BYTES: usize = 16;

/// Sanitizes a body that is a JSON object field by field, so the result is
/// still a JSON object within `ctx.body_limit`. A cut field ends in `…` and
/// the object gets `"truncated": true`.
fn clean_object(
    object: Map<String, Value>,
    ctx: &SanitizeContext,
    redact: &impl Fn(&str) -> String,
) -> Result<String, SanitizeError> {
    let mut value = Value::Object(object);
    let budget = ctx.body_limit.saturating_mul(PRE_REDACTION_FACTOR);
    let cap = leaf_cap(&value, budget);
    let mut truncated = false;
    value = clean_value(value, ctx, redact, cap, &mut truncated);
    let mut text = value.to_string();
    if truncated || text.len() > ctx.body_limit {
        if let Value::Object(map) = &mut value {
            map.insert("truncated".to_owned(), Value::Bool(true));
        }
        text = shrink_to_fit(&mut value, ctx.body_limit);
    }
    if patterns::contains_secret(&text) {
        return Err(SanitizeError::ResidualSecret);
    }
    Ok(text)
}

fn for_each_string(value: &mut Value, visit: &mut impl FnMut(&mut String)) {
    match value {
        Value::String(text) => visit(text),
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| for_each_string(item, visit)),
        Value::Object(map) => map
            .values_mut()
            .for_each(|item| for_each_string(item, visit)),
        _ => {}
    }
}

fn key_lengths(value: &Value, lengths: &mut Vec<usize>) {
    match value {
        Value::String(text) => lengths.push(text.len()),
        Value::Array(items) => items.iter().for_each(|item| key_lengths(item, lengths)),
        Value::Object(map) => {
            for (key, item) in map {
                lengths.push(key.len());
                key_lengths(item, lengths);
            }
        }
        _ => {}
    }
}

/// The per-string byte cap that keeps the total of all strings (keys
/// included) within `budget`: short strings keep their size, long ones share
/// what is left.
fn leaf_cap(value: &Value, budget: usize) -> usize {
    let mut lengths = Vec::new();
    key_lengths(value, &mut lengths);
    if lengths.iter().sum::<usize>() <= budget {
        return usize::MAX;
    }
    let (mut low, mut high) = (0, budget);
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        if lengths.iter().map(|len| (*len).min(mid)).sum::<usize>() <= budget {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    low.max(MIN_LEAF_BYTES)
}

fn clean_leaf(
    text: &str,
    ctx: &SanitizeContext,
    redact: &impl Fn(&str) -> String,
    cap: usize,
    truncated: &mut bool,
) -> String {
    let pre_cut = patterns::cut_before_redaction(text, cap);
    let was_cut = pre_cut.len() < text.len();
    let redacted = redact(pre_cut);
    let confined = patterns::confine_paths(&redacted, &ctx.hall_root);
    let mut out = patterns::redact_env_values(&confined, &ctx.env_values);
    if was_cut {
        *truncated = true;
        out.push('…');
    }
    out
}

fn clean_value(
    value: Value,
    ctx: &SanitizeContext,
    redact: &impl Fn(&str) -> String,
    cap: usize,
    truncated: &mut bool,
) -> Value {
    match value {
        Value::String(text) => Value::String(clean_leaf(&text, ctx, redact, cap, truncated)),
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| clean_value(item, ctx, redact, cap, truncated))
                .collect(),
        ),
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, item)| {
                    (
                        clean_leaf(&key, ctx, redact, cap, truncated),
                        clean_value(item, ctx, redact, cap, truncated),
                    )
                })
                .collect(),
        ),
        other => other,
    }
}

/// Serializes `value`, shortening its longest strings until it fits `limit`.
/// When nothing more can be shortened, falls back to a minimal object.
fn shrink_to_fit(value: &mut Value, limit: usize) -> String {
    loop {
        let text = value.to_string();
        if text.len() <= limit {
            return text;
        }
        let excess = text.len() - limit;
        if !shorten_longest(value, excess) {
            return minimal_object(value);
        }
    }
}

fn longest_len(value: &mut Value) -> usize {
    let mut best = 0;
    for_each_string(value, &mut |leaf| best = best.max(leaf.len()));
    best
}

/// Cuts the longest string by at least `excess` bytes (down to a floor).
/// False when no string can be shortened.
fn shorten_longest(value: &mut Value, excess: usize) -> bool {
    let target = longest_len(value);
    if target <= MIN_LEAF_BYTES + '…'.len_utf8() {
        return false;
    }
    let mut done = false;
    for_each_string(value, &mut |leaf| {
        if !done && leaf.len() == target {
            let keep = target
                .saturating_sub(excess)
                .saturating_sub('…'.len_utf8())
                .max(MIN_LEAF_BYTES);
            let cut = leaf.floor_char_boundary(keep);
            leaf.truncate(cut);
            leaf.push('…');
            done = true;
        }
    });
    done
}

fn minimal_object(value: &Value) -> String {
    let mut map = Map::new();
    if let Some(Value::String(tool)) = value.get("tool")
        && tool.len() <= MIN_LEAF_BYTES * 4
    {
        map.insert("tool".to_owned(), Value::String(tool.clone()));
    }
    map.insert("truncated".to_owned(), Value::Bool(true));
    Value::Object(map).to_string()
}

/// Redacts free text through the same pipeline as an observation body, bounded by `limit` bytes.
///
/// # Errors
///
/// [`SanitizeError::ResidualSecret`] when a secret survives redaction.
pub fn redact_text(
    text: &str,
    ctx: &SanitizeContext,
    limit: usize,
) -> Result<String, SanitizeError> {
    clean(text, ctx, limit, patterns::redact_secrets)
}

/// One place a secret pattern matched in a text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SecretFinding {
    /// The 1-based line where the match starts.
    pub line: usize,
    /// The pattern's name (`api_key`, `private_key`, …). Never the secret.
    pub pattern: &'static str,
}

/// Every place `text` matches one of the secret patterns [`redact_text`]
/// redacts, in line order. The whole text is searched (no bound), and the
/// matched text is never returned: callers refuse the content instead of
/// redacting it.
#[must_use]
pub fn find_secrets(text: &str) -> Vec<SecretFinding> {
    patterns::find_secrets(text)
        .into_iter()
        .map(|(line, pattern)| SecretFinding { line, pattern })
        .collect()
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/sanitize.rs"]
mod tests;
