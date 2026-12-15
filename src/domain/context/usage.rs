//! What a harness log says a session consumed. Counts, ids and model names
//! only: no prompt, output or header ever enters these types.

/// The harness that wrote a log.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Harness {
    ClaudeCode,
    Codex,
}

impl Harness {
    #[must_use]
    pub const fn verified_telemetry_version(self) -> &'static str {
        match self {
            Self::ClaudeCode => "2.1.337",
            Self::Codex => "0.174.0",
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
        }
    }
}

/// A harness session no `ivar` session is bound to, written `<harness>:<id>`.
/// The id holds only letters, digits, `-` and `_`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeSession {
    pub harness: Harness,
    pub id: String,
}

impl NativeSession {
    /// `None` when `id` is empty or holds anything but letters, digits, `-`
    /// and `_`.
    #[must_use]
    pub fn new(harness: Harness, id: &str) -> Option<Self> {
        let valid = !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        valid.then(|| Self {
            harness,
            id: id.to_owned(),
        })
    }

    /// Read `<claude-code|codex>:<id>`.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (harness, id) = text.split_once(':')?;
        let harness = match harness {
            "claude-code" => Harness::ClaudeCode,
            "codex" => Harness::Codex,
            _ => return None,
        };
        Self::new(harness, id)
    }
}

impl std::fmt::Display for NativeSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.harness.as_str(), self.id)
    }
}

/// What an importer reads, and what it cannot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Declaration {
    /// The harness version the parser was written against.
    pub harness_version: &'static str,
    pub fields: &'static [&'static str],
    pub coverage: &'static str,
}

/// One model request. A `None` could not be observed: it is never zero.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    /// Empty for the main agent.
    pub agent_id: String,
    pub request_id: String,
    pub model: Option<String>,
    pub at: Option<String>,
    /// Every input token of the request, cached ones included.
    pub input: u64,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
    /// The part of `cache_write` kept for an hour, priced apart.
    pub cache_write_1h: Option<u64>,
    pub output: u64,
    pub tool_calls: Option<u64>,
    pub context_window: Option<u64>,
}

/// What one log file yields.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Parsed {
    pub requests: Vec<Request>,
    pub harness_version: Option<String>,
    /// The application hosting the harness, when the log names it.
    pub host: Option<String>,
    pub reported_cost_usd: Option<f64>,
    /// Tool calls of the whole log.
    pub tool_calls: Option<u64>,
    /// Lines that could not be read.
    pub lost_lines: u64,
}

impl Parsed {
    /// Fold another log of the same session, such as a subagent's, into this.
    pub fn merge(&mut self, other: Self) {
        self.requests.extend(other.requests);
        self.harness_version = self.harness_version.take().or(other.harness_version);
        self.host = self.host.take().or(other.host);
        self.reported_cost_usd = self.reported_cost_usd.or(other.reported_cost_usd);
        self.tool_calls = match (self.tool_calls, other.tool_calls) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or_default() + b.unwrap_or_default()),
        };
        self.lost_lines += other.lost_lines;
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/context/usage.rs"]
mod tests;
