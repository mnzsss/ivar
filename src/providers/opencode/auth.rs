//! Read access to OpenCode's MCP OAuth credential store,
//! `<data_dir>/opencode/mcp-auth.json`.
//!
//! OpenCode writes it (`opencode mcp auth`); ivar only reads it, to report a
//! server's state and to check that a login landed, since that command exits
//! 0 even when it fails. A token ivar obtains stays in the hall.
//!
//! # Layering
//!
//! `providers` may import `domain`, `infra`, and `error`. Not `store`,
//! not `action`, not `harness`.

use camino::{Utf8Path, Utf8PathBuf};
use std::collections::BTreeMap;

use crate::domain::mcp::CredentialState;
use crate::error::{Failure, FixAction};
use crate::infra::{fs, json};

pub(crate) const LOGIN_SUBCOMMAND: [&str; 2] = ["mcp", "auth"];

/// `mcp-auth.json`'s path under `data_dir`. Split out so the path
/// arithmetic is a plain, deterministic function — no environment
/// variable to set up to exercise it.
pub(crate) fn store_path(data_dir: &Utf8Path) -> Utf8PathBuf {
    data_dir.join("opencode").join("mcp-auth.json")
}

/// Read the raw store map from the auth file. Absent file = empty map.
/// Invalid JSON = error.
pub(crate) fn read_map_under(
    data_dir: &Utf8Path,
) -> Result<BTreeMap<String, serde_json::Value>, Failure> {
    let path = store_path(data_dir);
    let store: Option<BTreeMap<String, serde_json::Value>> = json::read(&path)?;
    Ok(store.unwrap_or_default())
}

/// Whether OpenCode's own store shows a completed token exchange for
/// `server_name`.
///
/// `Ok(false)` for a missing file, a missing entry, or an entry with no
/// `tokens` — none of those are errors, they are simply "not authenticated
/// yet". An error here means the file exists but could not be read as JSON.
pub(crate) fn has_tokens_under(data_dir: &Utf8Path, server_name: &str) -> Result<bool, Failure> {
    let map = read_map_under(data_dir)?;
    Ok(map
        .get(server_name)
        .and_then(|value| value.get("tokens"))
        .is_some_and(serde_json::Value::is_object))
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawTokens {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_at: Option<f64>,
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawEntry {
    #[serde(default)]
    tokens: Option<RawTokens>,
}

/// Inspect OpenCode credentials under `data_dir` for `name`.
pub(crate) fn credential_state_under(
    data_dir: &Utf8Path,
    name: &str,
    now_s: f64,
) -> CredentialState {
    let path = store_path(data_dir);
    let content = match fs::read_text(&path) {
        Ok(Some(text)) => text,
        Ok(None) => return CredentialState::Missing,
        Err(_) => return CredentialState::Unknown,
    };

    let map: BTreeMap<String, RawEntry> = match serde_json::from_str(&content) {
        Ok(m) => m,
        Err(_) => return CredentialState::Unknown,
    };

    let Some(entry) = map.get(name) else {
        return CredentialState::Missing;
    };

    let Some(tokens) = &entry.tokens else {
        return CredentialState::Missing;
    };

    let Some(access_token) = &tokens.access_token else {
        return CredentialState::Missing;
    };

    if access_token.trim().is_empty() {
        return CredentialState::Missing;
    }

    match tokens.expires_at {
        Some(exp) if exp <= now_s => {
            if tokens
                .refresh_token
                .as_ref()
                .is_some_and(|rt| !rt.trim().is_empty())
            {
                CredentialState::Expired
            } else {
                CredentialState::Missing
            }
        }
        _ => CredentialState::Authenticated,
    }
}

/// `opencode mcp auth` exits 0 even when it prints `Authentication failed`
/// (measured 2026-08-26), so the store is the only honest answer.
pub(crate) fn verify_authenticated(name: &str) -> Result<(), Failure> {
    verify_authenticated_under(&fs::data_dir()?, name)
}

pub(crate) fn verify_authenticated_under(data_dir: &Utf8Path, name: &str) -> Result<(), Failure> {
    if has_tokens_under(data_dir, name)? {
        return Ok(());
    }
    Err(Failure::failed(
        "mcp.auth_not_verified",
        format!(
            "`opencode mcp auth {name}` exited 0, but no tokens for \
             `{name}` were found in OpenCode's own credential store"
        ),
    )
    .expected("a `tokens` entry for this server in OpenCode's mcp-auth.json")
    .actual(
        "no tokens present - `opencode mcp auth` exits 0 even when it prints \
         `Authentication failed` (measured 2026-08-26)",
    )
    .fix(FixAction::safe(
        "mcp.retry_auth",
        "Read the command's output above, then run `ivar mcp auth` again.",
    )))
}

#[cfg(test)]
#[path = "../../../tests/unit/providers/opencode/auth.rs"]
mod tests;
