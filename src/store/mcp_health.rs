//! The last `tools/call` outcome the HTTP proxy saw for one MCP server.
//!
//! One file per server, `.ivar/context/mcp-health/<sha256 of the name>.json`,
//! version 1, owner-only. It holds an outcome and two times, never a URL, a
//! tool, a request id, a body, an error message, a person or a token: the
//! definition and the login are kept as digests and a random generation.
//!
//! Nothing is read when the manifest turns context telemetry off, and the
//! callers of [`record`] do not call it then.

use std::io;

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};

use crate::domain::mcp::McpServerDef;
use crate::error::Failure;
use crate::infra::{fs, hash};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::mcp_tokens;

/// The only format version.
pub const VERSION: u32 = 1;

/// Seconds a summary is trusted for: 30 days.
const MAX_AGE_S: u64 = 30 * 24 * 60 * 60;

/// How a `tools/call` ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HealthOutcome {
    Success,
    Failure,
}

/// What is stored for one server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpHealth {
    pub version: u32,
    /// Digest of the definition the outcome was observed against.
    pub definition_digest: String,
    /// The login generation the outcome was observed under; `None` for a
    /// server that has no login.
    pub login_id: Option<String>,
    pub last_outcome: HealthOutcome,
    /// Unix seconds of the last counted outcome.
    pub last_result_at: u64,
    /// Unix seconds of the last success, when there was one.
    pub last_success_at: Option<u64>,
}

/// One observed outcome, before it is merged into the stored summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthSample {
    pub definition_digest: String,
    pub login_id: Option<String>,
    pub outcome: HealthOutcome,
    /// Unix seconds.
    pub at: u64,
}

/// A digest of what makes `server` the same destination: its name, its
/// transport, and its URL or its command and arguments. Changing any of them,
/// a rename included, changes the digest.
#[must_use]
pub fn definition_digest(server: &McpServerDef) -> String {
    let mut parts: Vec<&str> = vec![&server.type_, &server.name];
    if let Some(url) = &server.url {
        parts.push(url);
    }
    if let Some(command) = &server.command {
        parts.push(command);
    }
    parts.extend(server.args.iter().flatten().map(String::as_str));
    // The NUL cannot occur in the parts, so no two lists share a framing.
    hash::text(&parts.join("\0"))
}

fn file(layout: &Layout, server: &str) -> Utf8PathBuf {
    layout
        .mcp_health_dir()
        .join(format!("{}.json", hash::text(server)))
}

/// Telemetry is on unless the manifest turns it off; a manifest that cannot be
/// read leaves it off.
#[must_use]
pub fn enabled(layout: &Layout) -> bool {
    match Manifest::read(layout) {
        Ok(Some(manifest)) => manifest.context_telemetry(),
        Ok(None) => true,
        Err(_) => false,
    }
}

fn other(failure: impl std::fmt::Display) -> io::Error {
    io::Error::other(failure.to_string())
}

/// Fold `sample` into the summary of `server`. A sample for another definition
/// or login replaces it; one older than the last counted outcome only counts
/// as a success when it is one. The caller checks that telemetry is on, so the
/// manifest is not read per call.
///
/// # Errors
///
/// Returns the error of locking or writing the file.
pub fn record(layout: &Layout, server: &str, sample: HealthSample) -> io::Result<()> {
    let _lock = mcp_tokens::lock_server(layout, server).map_err(|f: Failure| other(f.what))?;
    let path = file(layout, server);
    let stored = fs::read_text(&path)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<McpHealth>(&text).ok())
        .filter(|stored| {
            stored.version == VERSION
                && stored.definition_digest == sample.definition_digest
                && stored.login_id == sample.login_id
        });
    let success_at = (sample.outcome == HealthOutcome::Success).then_some(sample.at);
    let next = match stored {
        Some(stored) if stored.last_result_at > sample.at => McpHealth {
            last_success_at: stored.last_success_at.max(success_at),
            ..stored
        },
        stored => McpHealth {
            version: VERSION,
            definition_digest: sample.definition_digest,
            login_id: sample.login_id,
            last_outcome: sample.outcome,
            last_result_at: sample.at,
            last_success_at: stored.and_then(|s| s.last_success_at).max(success_at),
        },
    };
    let json = serde_json::to_vec_pretty(&next).map_err(other)?;
    fs::write_sensitive_atomic(&path, &json).map_err(other)
}

/// The summary of `server`, when it holds for the definition and login given
/// at `now` (Unix seconds): the version is known, the digest and the login
/// generation are the stored ones, and it is at most 30 days old. A success
/// older than that is dropped from it. `None` is "unknown", also when
/// telemetry is off.
#[must_use]
pub fn read(
    layout: &Layout,
    server: &str,
    definition_digest: &str,
    login_id: Option<&str>,
    now: u64,
) -> Option<McpHealth> {
    if !enabled(layout) {
        return None;
    }
    read_stored(layout, server, definition_digest, login_id, now)
}

/// [`read`] for a caller that already knows telemetry is on, so the manifest
/// is not parsed again for every server.
#[must_use]
pub fn read_stored(
    layout: &Layout,
    server: &str,
    definition_digest: &str,
    login_id: Option<&str>,
    now: u64,
) -> Option<McpHealth> {
    let text = fs::read_text(&file(layout, server)).ok().flatten()?;
    let mut health: McpHealth = serde_json::from_str(&text).ok()?;
    let fresh = |at: u64| at <= now && now - at <= MAX_AGE_S;
    if health.version != VERSION
        || health.definition_digest != definition_digest
        || health.login_id.as_deref() != login_id
        || !fresh(health.last_result_at)
    {
        return None;
    }
    health.last_success_at = health.last_success_at.filter(|at| fresh(*at));
    Some(health)
}

/// Delete the summary of `server`, under its lock.
///
/// # Errors
///
/// Returns [`Failure`] if the lock or the file cannot be handled.
pub fn forget_server(layout: &Layout, server: &str) -> Result<(), Failure> {
    let path = file(layout, server);
    if !fs::exists(&path)? {
        return Ok(());
    }
    let _lock = mcp_tokens::lock_server(layout, server)?;
    fs::remove_file(&path)?;
    Ok(())
}

/// Delete every summary. Returns whether there were any.
///
/// # Errors
///
/// Returns [`Failure`] if the directory cannot be removed.
pub fn forget_all(layout: &Layout) -> Result<bool, Failure> {
    let dir = layout.mcp_health_dir();
    let existed = fs::exists(&dir)?;
    fs::remove_path(&dir)?;
    Ok(existed)
}

#[cfg(test)]
#[path = "../../tests/unit/store/mcp_health.rs"]
mod tests;
