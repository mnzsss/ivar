//! What a local gateway reports about the usage that passed through it.
//! Numbers, ids and model names only. A gateway counts with the provider's
//! own tokenizer, so these counts are labelled and never compared silently
//! with the `o200k` estimates of an inventory.

/// The telemetry `harness` of the OmniRouter source.
pub const OMNIROUTER: &str = "omnirouter";

/// How a gateway source was measured.
pub const METHOD: &str = "gateway";

/// Whose tokenizer produced the counts.
pub const TOKENIZER: &str = "provider";

/// What the source says about whom it attributes usage to.
pub const ATTRIBUTION: &str = "unattributed";

/// The session id of usage the gateway did not tie to one of its sessions.
pub const UNASSIGNED: &str = "unassigned";

/// The OmniRouter version the tables below were verified against.
pub const VERIFIED_VERSION: &str = "16.4.2";

/// The tables and columns the importer selects, and nothing else, so a
/// database lacking only an unused column still imports. `output` is
/// `tokens_output` as the gateway reports it; `tokens_reasoning` is not
/// read or added, so a model whose reasoning tokens are counted apart from
/// its output can show an output lower than what was billed.
pub const REQUIRED: &[(&str, &[&str])] = &[
    (
        "usage_history",
        &[
            "provider",
            "model",
            "tokens_input",
            "tokens_output",
            "tokens_cache_read",
            "tokens_cache_creation",
            "timestamp",
            "agent_session_id",
        ],
    ),
    ("agent_sessions", &["id", "client"]),
    ("_omniroute_migrations", &[]),
];

/// The `table.column` entries the database lacks. `columns_of` returns the
/// columns of a table, empty when the table does not exist.
pub fn gaps(columns_of: impl Fn(&str) -> Vec<String>) -> Vec<String> {
    let mut missing = Vec::new();
    for (table, required) in REQUIRED {
        let present = columns_of(table);
        if present.is_empty() {
            missing.push((*table).to_owned());
            continue;
        }
        missing.extend(
            required
                .iter()
                .filter(|column| !present.iter().any(|p| p == *column))
                .map(|column| format!("{table}.{column}")),
        );
    }
    missing
}

/// One session and model, as the gateway totals them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelUsage {
    pub provider: String,
    pub model: String,
    pub requests: u64,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    /// The latest `timestamp` of the rows, ISO UTC.
    pub at: Option<String>,
}

impl ModelUsage {
    /// Stable key of one provider and model within a session.
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}/{}", self.provider, self.model)
    }
}

/// Everything the gateway attributes to one of its own sessions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GatewaySession {
    pub id: String,
    pub client: Option<String>,
    pub models: Vec<ModelUsage>,
}

/// What reading the gateway yielded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dump {
    /// The latest migration the gateway recorded.
    pub schema_version: Option<String>,
    pub sessions: Vec<GatewaySession>,
}
