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
/// the object gets `"truncated": true` (an existing `truncated` field moves to
/// `payload_truncated`). Keys are cut to at most an eighth of the limit, and
/// keys that collide afterwards get a `#n` suffix. When even the shortest
/// strings do not fit, only `tool`, `truncated` and `fields_dropped` remain.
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
            if let Some(original) = map.remove("truncated") {
                map.insert("payload_truncated".to_owned(), original);
            }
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
        Value::Object(map) => {
            Value::Object(map.into_iter().fold(Map::new(), |mut out, (key, item)| {
                let key_cap = cap.min(ctx.body_limit / 8).max(MIN_LEAF_BYTES);
                let mut name = clean_leaf(&key, ctx, redact, key_cap, truncated);
                let mut n = 1;
                while out.contains_key(&name) {
                    n += 1;
                    name = format!("{name}#{n}");
                }
                out.insert(name, clean_value(item, ctx, redact, cap, truncated));
                out
            }))
        }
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
        if !shorten_strings(value, excess) {
            return minimal_object(value);
        }
    }
}

/// Cuts every string longer than a shared cap in one pass, so the cost does
/// not grow with the number of strings. False when nothing could be shortened.
fn shorten_strings(value: &mut Value, excess: usize) -> bool {
    let mut lengths = Vec::new();
    for_each_string(value, &mut |leaf| lengths.push(leaf.len()));
    let ellipsis = '…'.len_utf8();
    let budget = lengths
        .iter()
        .sum::<usize>()
        .saturating_sub(excess.saturating_add(ellipsis.saturating_mul(lengths.len())));
    let (mut low, mut high) = (0, lengths.iter().copied().max().unwrap_or(0));
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        if lengths.iter().map(|len| (*len).min(mid)).sum::<usize>() <= budget {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    let cap = low.max(MIN_LEAF_BYTES);
    let mut changed = false;
    for_each_string(value, &mut |leaf| {
        if leaf.len() > cap + ellipsis {
            let cut = leaf.floor_char_boundary(cap);
            leaf.truncate(cut);
            leaf.push('…');
            changed = true;
        }
    });
    changed
}

fn minimal_object(value: &Value) -> String {
    let mut map = Map::new();
    if let Some(Value::String(tool)) = value.get("tool")
        && tool.len() <= MIN_LEAF_BYTES * 4
    {
        map.insert("tool".to_owned(), Value::String(tool.clone()));
    }
    map.insert("truncated".to_owned(), Value::Bool(true));
    map.insert("fields_dropped".to_owned(), Value::Bool(true));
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
