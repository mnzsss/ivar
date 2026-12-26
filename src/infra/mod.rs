//! Adapters to the outside world.
//!
//! Everything here is a boundary: the filesystem, subprocesses, terminals, the
//! network. `infra` may import [`crate::error`] and nothing else from this crate
//! — it is the bottom of the layering.
//!
//! The rule that makes this worth having: **no other module touches `std::fs`,
//! `std::process`, or `serde_json`'s writers directly.** When a primitive is
//! missing, it gets added here rather than reached around.

pub mod browser;
pub mod capture_proxy;
pub mod clock;
pub mod docker;
pub mod figma;
pub mod frontmatter;
pub mod fs;
pub mod git_url;
pub mod github;
pub mod graph;
pub mod hash;
pub mod http_callback;
pub mod json;
pub(crate) mod mcp_catalog;
pub mod mcp_key;
pub mod mcp_oauth;
pub mod mcp_upstream;
pub mod oauth;
pub mod proc;
pub mod progress;
pub mod release;
pub mod slack;
pub mod systemd;
pub mod table;
pub mod telegram;
pub mod term;
pub mod tokenize;
pub mod url;
pub mod webhook;
