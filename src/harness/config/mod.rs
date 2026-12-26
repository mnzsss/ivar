//! The hall's MCP server config materialisation, plus the shared session
//! bootstrap block and managed provider artifacts.
//!
//! The canonical hall instructions and the provider root aliases live in
//! [`instructions`] — this module's job is everything else `harness::config`
//! materialises: the MCP server definitions at the hall root (omp's under
//! `.omp/`), managed provider artifacts (hooks and plugins), and the session
//! bootstrap block (see [`session`]).
//!
//! # MCP config materialisation: one key at a time
//!
//! The hall's MCP server definitions materialise at the hall root — `.mcp.json`
//! for Claude Code, `opencode.json` for OpenCode, `.omp/mcp.json` for omp —
//! discovered by walk-up from every session's View Dir. [`materialise_mcp`]
//! and [`remove_mcp`] apply the "the file belongs to the user" rule with a
//! JSON key standing in for the marker pair:
//!
//! - `ivar` owns only the server entries it wrote, in every one of these files:
//!   the user's servers stay, and one under a name the hall needs is refused.
//! - `opencode.json` is OpenCode's **general** config — model, permissions,
//!   MCP all live there. Every other key the user wrote is left untouched, and a
//!   file that cannot be parsed as a JSON object is never clobbered.
//!
//! The two harnesses spell the same definition differently, and the
//! translation lives here: Claude Code's `mcpServers` entries keep
//! `command`/`args`/`env` as separate fields; OpenCode's `mcp` entries turn
//! `stdio` into `local` (with `command` as one array) and `sse`/`streamable-http`
//! into `remote`, and rename `env` to `environment`. The `$schema` key OpenCode
//! expects accompanies its `mcp` key.
//!
//! # Idempotence is checked, not assumed
//!
//! [`materialise_mcp`] compares before writing and reports
//! [`Change::Unchanged`] when the content already matches. That is not an
//! optimisation. `ivar sync` is
//! what people run after every `git pull`; a version that rewrote the file each
//! time would put a spurious modification in `git status` on every run, and a
//! tool that dirties your working tree for no reason is a tool you stop
//! running.
//!
//! # Reference
//!
//! The OpenCode `$schema` URL and the `mcp` key shape come from OpenCode's own
//! docs (`opencode.ai/docs/config`, `opencode.ai/docs/mcp-servers`), the same
//! sources
//! [`Provider::mcp_config_path`](crate::domain::provider::Provider::mcp_config_path)
//! cites.

use crate::error::{Failure, FixAction};
use crate::infra::fs;
use crate::infra::json;

pub(crate) mod agent;
pub(crate) mod artifact;
mod codex;
mod doc;
mod mcp;
pub(crate) mod session;
mod settings;
mod tool_filter;

pub mod instructions;

pub use instructions::{Change, MANAGED_END, MANAGED_START, build_block, materialise, remove};
pub use mcp::{materialise_mcp, remove_mcp};
pub use settings::{materialise_settings, materialise_settings_with, remove_settings};
pub use tool_filter::materialise_claude_tool_filters;

/// Materialise Codex's hooks into `.codex/hooks.json` at `path`.
///
/// # Errors
///
/// Returns [`Error`] if the file cannot be parsed as a JSON object or written.
pub fn materialise_codex_hooks(path: &camino::Utf8Path, capture: bool) -> Result<Change, Error> {
    codex::materialise_hooks(path, capture)
}

/// Materialise the Codex per-server tool filters into the project config at
/// `path`.
///
/// # Errors
///
/// Returns [`Error`] if the file is not valid TOML or cannot be written.
pub fn materialise_codex_tool_filters(
    path: &camino::Utf8Path,
    hall: &crate::domain::name::HallName,
    filters: &[crate::domain::context::tool_filter::ServerFilter],
) -> Result<Change, Error> {
    codex::materialise_tool_filters(path, hall, filters)
}

/// Take ivar's hooks out of Codex's `.codex/hooks.json` at `path`.
///
/// # Errors
///
/// Returns [`Error`] if the file cannot be parsed as JSON or written.
pub fn remove_codex_hooks(path: &camino::Utf8Path) -> Result<Change, Error> {
    codex::remove_hooks(path)
}

/// Everything that can go wrong maintaining an MCP config or managed artifact.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Something failed reading, writing, or serialising an MCP config — the
    /// wrapped error is `infra::json`'s own, which already distinguishes the
    /// mechanical cause.
    #[error("could not maintain the MCP config `{path}`: {source}")]
    Mcp {
        path: camino::Utf8PathBuf,
        #[source]
        source: json::Error,
    },
    /// The MCP config parsed as JSON but is not an object, so there is no safe
    /// way to merge the `mcp`.
    #[error("`{path}` is not a JSON object; ivar will not overwrite it")]
    McpNotObject { path: camino::Utf8PathBuf },
    /// The MCP config's servers key holds something other than an object.
    #[error("`{key}` in `{path}` is not a JSON object; ivar will not overwrite it")]
    McpKeyNotObject {
        path: camino::Utf8PathBuf,
        key: &'static str,
    },
    /// A Claude Code settings key holds a shape ivar cannot edit.
    #[error("`{key}` in `{path}` is not {expected}; ivar will not overwrite it")]
    SettingsShape {
        path: camino::Utf8PathBuf,
        key: &'static str,
        expected: &'static str,
    },
    /// The MCP config already holds a server, not written by ivar, under the
    /// name a hall server materialises as.
    #[error("`{path}` already has an MCP server `{name}` that ivar did not write")]
    McpServerConflict {
        path: camino::Utf8PathBuf,
        name: String,
    },
    /// Something failed reading, writing, or removing a managed artifact.
    #[error("could not maintain the managed artifact `{path}`: {source}")]
    Artifact {
        path: camino::Utf8PathBuf,
        #[source]
        source: fs::Error,
    },
    /// Codex's `config.toml` cannot be edited without losing the user's content.
    #[error("could not maintain the Codex config `{path}`: {message}")]
    CodexConfig {
        path: camino::Utf8PathBuf,
        message: String,
    },
    /// Codex's `config.toml` already holds a server, not written by ivar,
    /// under the name a hall server materialises as.
    #[error("`{path}` already has an MCP server `{name}` that ivar did not write")]
    CodexServerConflict {
        path: camino::Utf8PathBuf,
        name: String,
    },
    /// An MCP server definition uses an unsupported transport.
    #[error("MCP server `{name}` uses unsupported transport `{transport}`")]
    InvalidMcpTransport { name: String, transport: String },
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        match error {
            Error::Mcp { path, source } => {
                let failure: Failure = source.into();
                failure.fix(FixAction::safe(
                    "harness.check_mcp_config",
                    format!(
                        "Check that `{path}` is valid JSON and writable, then run `ivar sync` again."
                    ),
                ))
            }
            Error::McpNotObject { path } => Failure::blocked(
                "harness.mcp_not_an_object",
                format!("`{path}` is not a JSON object"),
            )
            .expected("a JSON object at the hall root")
            .actual("some other JSON shape")
            .fix(FixAction::safe(
                "harness.fix_mcp_config",
                format!("Make `{path}` a JSON object (or remove it), then run `ivar sync` again."),
            )),
            Error::McpKeyNotObject { path, key } => Failure::blocked(
                "harness.mcp_not_an_object",
                format!("`{key}` in `{path}` is not a JSON object"),
            )
            .expected(format!("`{key}` to be a JSON object of MCP servers"))
            .actual("some other JSON shape")
            .fix(FixAction::safe(
                "harness.fix_mcp_config",
                format!(
                    "Make `{key}` in `{path}` a JSON object (or remove it), then run `ivar sync` again."
                ),
            )),
            Error::SettingsShape {
                path,
                key,
                expected,
            } => Failure::blocked(
                "harness.settings_shape",
                format!("`{key}` in `{path}` is not {expected}"),
            )
            .expected(format!("`{key}` to be {expected}"))
            .actual("some other JSON shape")
            .fix(FixAction::safe(
                "harness.fix_settings_shape",
                format!("Make `{key}` in `{path}` {expected} (or remove it), then run `ivar session connect` for this session again."),
            )),
            Error::McpServerConflict { path, name } => Failure::blocked(
                "harness.mcp_server_conflict",
                format!("`{path}` already has an MCP server `{name}` that ivar did not write"),
            )
            .expected(format!("no server named `{name}` but the one ivar writes"))
            .actual(format!("a server named `{name}` that does not run what the hall declares"))
            .fix(FixAction::safe(
                "harness.rename_mcp_server",
                format!(
                    "Rename or remove `{name}` in `{path}` (ivar writes the hall's server under that name), then run `ivar sync` again."
                ),
            )),
            Error::Artifact { path, source } => {
                let failure: Failure = source.into();
                failure.fix(FixAction::safe(
                    "harness.check_artifact_path",
                    format!(
                        "Check that `{path}` is accessible and writable, then run `ivar sync` again."
                    ),
                ))
            }
            Error::CodexConfig { path, message } => Failure::blocked(
                "harness.codex_config_invalid",
                format!("`{path}` cannot be updated: {message}"),
            )
            .expected("a TOML file Codex can read")
            .actual(message)
            .fix(FixAction::safe(
                "harness.fix_codex_config",
                format!("Fix `{path}` (or remove it), then run `ivar sync` again."),
            )),
            Error::CodexServerConflict { path, name } => Failure::blocked(
                "harness.codex_server_conflict",
                format!("`{path}` already has an MCP server `{name}` that ivar did not write"),
            )
            .expected(format!("no server named `{name}` but the one ivar marks as its own"))
            .actual(format!("`[mcp_servers.{name}]` without ivar's `# managed by ivar` marker"))
            .fix(FixAction::safe(
                "harness.rename_codex_server",
                format!(
                    "Rename or remove `[mcp_servers.{name}]` in `{path}` (ivar writes the hall's server under that name), then run `ivar sync` again."
                ),
            )),
            Error::InvalidMcpTransport { name, transport } => Failure::blocked(
                "harness.invalid_mcp_transport",
                format!("MCP server `{name}` uses unsupported transport `{transport}`"),
            )
            .expected("MCP transport to be `http` or `local`")
            .actual(format!("`{name}` uses unsupported `{transport}`"))
            .fix(FixAction::safe(
                "harness.fix_mcp_transport",
                format!("Change `{name}`'s transport to `http` or `local`."),
            )),
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/harness/config.rs"]
mod tests;
