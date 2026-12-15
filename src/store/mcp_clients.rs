//! The OAuth client this machine uses for each MCP server:
//! `.ivar/secrets/mcp-clients/<server>.json`, owner-only (`0600` on Unix). A
//! client issued with a secret is per person and never reaches `ivar.json`.
//!
//! Written by `ivar mcp auth`, `ivar sync`'s migration, and removed by `ivar mcp
//! edit` and `ivar mcp remove`; all are one-shot commands a person runs, so
//! unlike the token store (which the long-lived proxy also writes) there is no
//! lock.

use camino::Utf8PathBuf;

use crate::error::{Failure, FixAction};
use crate::infra::fs;
use crate::infra::oauth::AuthMode;
use crate::infra::url::encode_component;
use crate::store::layout::Layout;

/// The OAuth client registered for one server on this machine.
#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct McpClient {
    /// The server URL the client was registered for; empty in a file written
    /// before clients were bound to one.
    #[serde(default)]
    pub server_url: String,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub auth_mode: AuthMode,
}

impl std::fmt::Debug for McpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpClient")
            .field("server_url", &self.server_url)
            .field("client_id", &self.client_id)
            .field("auth_mode", &self.auth_mode)
            .finish_non_exhaustive()
    }
}

/// The manifest does not restrict server names, so the name is percent-encoded:
/// no `/` or `\` survives and the file stays in the clients directory.
fn client_file(layout: &Layout, server: &str) -> Utf8PathBuf {
    let name = encode_component(server, false);
    layout.mcp_clients_dir().join(format!("{name}.json"))
}

/// The stored client of `server`, `None` when there is none.
///
/// # Errors
///
/// Returns [`Failure`] if the file is readable by others than its owner,
/// cannot be read, or does not parse.
pub fn read(layout: &Layout, server: &str) -> Result<Option<McpClient>, Failure> {
    let path = client_file(layout, server);
    #[cfg(unix)]
    {
        if let Some(mode) = fs::unix_mode(&path)?
            && mode & 0o177 != 0
        {
            return Err(Failure::blocked(
                "mcp_clients.insecure_mode",
                format!("{path} is not owner-only"),
            )
            .expected("mode 0600")
            .actual(format!("mode {:04o}", mode & 0o777))
            .fix(FixAction::safe(
                "mcp_clients.chmod",
                format!(
                    "Run `chmod 600 {path}`, or delete {path} and run `ivar mcp auth {server}` \
                     to register a new client."
                ),
            )));
        }
    }
    let Some(text) = fs::read_text(&path)? else {
        return Ok(None);
    };
    // The serde message quotes the offending value, so only the position goes out.
    serde_json::from_str(&text).map(Some).map_err(|error| {
        Failure::blocked("mcp_clients.unreadable", format!("could not parse {path}"))
            .expected("a client file written by `ivar mcp auth`")
            .actual(format!(
                "invalid JSON at line {} column {}",
                error.line(),
                error.column()
            ))
            .fix(FixAction::unsafe_(
                "mcp_clients.reregister",
                format!("Delete {path} and run `ivar mcp auth {server}` to register a new client."),
            ))
    })
}

/// The stored client of `server` when it was registered for `url` (or before
/// clients recorded their URL); `None` otherwise, so a server whose `url`
/// changed gets a new client.
///
/// # Errors
///
/// As [`read`].
pub fn read_for(layout: &Layout, server: &str, url: &str) -> Result<Option<McpClient>, Failure> {
    Ok(read(layout, server)?
        .filter(|client| client.server_url.is_empty() || client.server_url == url))
}

/// Replace the stored client of `server`.
///
/// # Errors
///
/// Returns [`Failure`] if the file cannot be written.
pub fn write(layout: &Layout, server: &str, client: &McpClient) -> Result<(), Failure> {
    fs::ensure_dir(&layout.mcp_clients_dir())?;
    let path = client_file(layout, server);
    let json = serde_json::to_vec_pretty(client).map_err(|_| {
        Failure::failed(
            "mcp_clients.unserialisable",
            format!("could not serialise {path}"),
        )
    })?;
    fs::write_sensitive_atomic(&path, &json)?;
    Ok(())
}

/// Delete the stored client of `server`; `true` when a file was deleted.
///
/// # Errors
///
/// Returns [`Failure`] if the file exists and cannot be removed.
pub fn remove(layout: &Layout, server: &str) -> Result<bool, Failure> {
    let path = client_file(layout, server);
    if !fs::exists(&path)? {
        return Ok(false);
    }
    fs::remove_file(&path)?;
    Ok(true)
}

#[cfg(test)]
#[path = "../../tests/unit/store/mcp_clients.rs"]
mod tests;
