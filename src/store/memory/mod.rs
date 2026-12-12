//! The hall memory database, `.ivar/memory.db`, and the one-time split that
//! moved the code graph out of that path into `.ivar/graph.db`.

pub mod anchors;
pub mod approvals;
pub mod automation;
pub mod context;
pub mod conversations;
pub mod coordination;
pub mod db;
pub mod findings_history;
pub mod fingerprints;
pub mod observation_search;
pub mod observations;
pub mod page_source;
pub mod pages;
pub mod retention;
pub mod schema;
pub mod split;
pub mod spool;
pub mod task_attempts;
pub mod telemetry;
pub mod usage;
