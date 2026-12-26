//! On-disk persistence. Owns the file layout, and nothing else.
//!
//! `store` may import [`crate::domain`], [`crate::infra`] and [`crate::error`].
//! It may not import `git`, `harness`, `tui`, or `action`.
//!
//! Every write goes through `infra::json::write_canonical` and every path comes
//! from [`layout`]. No module outside `store` computes a path under a hall.

pub mod agent;
pub mod agent_secrets;
pub mod capture_proxy_state;
pub mod captures;
pub mod context_proposals;
pub mod context_semantic;
pub mod discovery;
pub mod feature;
pub mod feedback;
pub mod gitignore;
pub mod global;
pub mod graph;
pub mod harness_profile;
pub mod layout;
pub mod local_overlay;
pub mod manifest;
pub mod mcp_clients;
pub mod mcp_health;
pub mod mcp_secrets;
pub mod mcp_tokens;
pub mod memory;
pub mod omnirouter;
pub mod render;
pub mod review;
pub mod script;
pub mod session;
pub mod setup_receipt;
pub mod skill;
pub mod versioned;
pub mod workflow_state;

#[cfg(test)]
#[path = "../../tests/unit/store/on_disk_format.rs"]
mod on_disk_format_tests;
