//! Codex's MCP login.
//!
//! `codex mcp login <NAME>` exists (measured against codex-cli 0.172.0) and
//! reads the server from the project's `.codex/config.toml`. Codex keeps its
//! OAuth tokens in its own store (the OS keyring or
//! `$CODEX_HOME/.credentials.json`), in a layout ivar does not write, so
//! `install_credentials` is `Ok(false)` and `credential_state` cannot answer
//! from files: `live_states` (`codex mcp list --json`) is the probe.

/// The subcommand after the binary: `codex mcp login <materialised name>`.
/// It reads the server from the project's `.codex/config.toml`, which Codex
/// loads only when it trusts the hall; `ivar mcp auth` checks that first.
pub(crate) const LOGIN_SUBCOMMAND: [&str; 2] = ["mcp", "login"];
