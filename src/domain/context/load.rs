//! What a session or agent actually loaded.

use super::source::{Observability, SourceId};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextLoad {
    pub session: String,
    pub agent: String,
    pub provider: String,
    pub observability: Observability,
    /// RFC 3339 time of the load.
    pub at: String,
    pub sources: Vec<SourceId>,
}
