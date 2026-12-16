//! The hall's OAuth tokens for its MCP servers.
//!
//! One file per server, `.ivar/secrets/mcp-tokens/<server>.json`, owner-only
//! (`0600` on Unix). [`McpToken`] redacts its `Debug`, and no failure here
//! carries file content.

use camino::Utf8PathBuf;

use crate::domain::mcp::CredentialState;
use crate::domain::sanitize::find_secrets;
use crate::error::Failure;
use crate::infra::fs;
use crate::infra::oauth::{AuthMode, REFRESH_REJECTED, Tokens};
use crate::infra::url::encode_component;
use crate::store::layout::Layout;

/// Seconds an access token must have left to be used without a refresh.
const EXPIRY_MARGIN_S: f64 = 60.0;

/// What ivar keeps for one MCP server it logged in to.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct McpToken {
    pub server_url: String,
    pub token_endpoint: String,
    pub resource: Option<String>,
    pub client_id: String,
    pub client_secret: Option<String>,
    pub auth_mode: AuthMode,
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// Unix seconds. `None`: valid until the server says otherwise. `0`: the
    /// server refused it and nothing can renew it.
    pub expires_at: Option<f64>,
    /// A display alias the user gave at login (`--account-label`). Never read
    /// from the remote server: ivar does not claim to know the account.
    #[serde(default)]
    pub account_label: Option<String>,
    /// A random identifier of this login, new for every login and kept by a
    /// refresh.
    #[serde(default)]
    pub login_id: Option<LoginId>,
}

/// The longest account label, in characters.
const ACCOUNT_LABEL_MAX: usize = 32;

/// Refuse an account label that is not 1-32 characters of `[A-Za-z0-9_-]` or
/// that looks like a secret. The label is never echoed back.
///
/// # Errors
///
/// Returns [`Failure`] naming the rule that failed.
pub fn validate_account_label(label: &str) -> Result<(), Failure> {
    let well_formed = !label.is_empty()
        && label.chars().count() <= ACCOUNT_LABEL_MAX
        && label
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if !well_formed {
        return Err(Failure::blocked(
            "mcp.account_label_invalid",
            "the account label must be 1-32 characters of letters, digits, `_` or `-`",
        )
        .expected("--account-label of 1-32 characters from [A-Za-z0-9_-]"));
    }
    if !find_secrets(label).is_empty() {
        return Err(Failure::blocked(
            "mcp.account_label_secret",
            "the account label looks like a secret",
        )
        .expected("a short alias for the account, not a credential"));
    }
    Ok(())
}

/// The random identifier of one login: new for every login, kept by a refresh.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct LoginId(String);

impl LoginId {
    /// A new random login identifier.
    #[must_use]
    pub fn generate() -> Self {
        Self(uuid::Uuid::new_v4().simple().to_string())
    }

    /// The identifier as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Redacted: only the non-secret `account_label` and `login_id` are shown, so a
/// new field has to be added here on purpose.
impl std::fmt::Debug for McpToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpToken")
            .field("account_label", &self.account_label)
            .field("login_id", &self.login_id)
            .finish_non_exhaustive()
    }
}

/// The manifest does not restrict server names, so the name is percent-encoded:
/// no `/` or `\` survives and the file stays in the token directory.
fn server_file(layout: &Layout, server: &str, extension: &str) -> Utf8PathBuf {
    let name = encode_component(server, false);
    layout.mcp_tokens_dir().join(format!("{name}.{extension}"))
}

/// Hold the server's lock for a short update of something kept beside its
/// token. Never held across the network, a subprocess or a refresh.
///
/// # Errors
///
/// Returns [`Failure`] if the lock file cannot be created or locked.
pub fn lock_server(layout: &Layout, server: &str) -> Result<std::fs::File, Failure> {
    fs::ensure_dir(&layout.mcp_tokens_dir())?;
    Ok(fs::lock_exclusive(&server_file(layout, server, "lock"))?)
}

/// The generation of the login `server` holds for `server_url`: `Some(None)`
/// when it holds no token, `Some(Some(id))` for a login with an identifier, and
/// `None` when the token cannot be read or is a login with no identifier, so no
/// generation can be trusted.
#[must_use]
pub fn login_generation(layout: &Layout, server: &str, server_url: &str) -> Option<Option<String>> {
    match read_issued_for(layout, server, server_url) {
        Ok(None) => Some(None),
        Ok(Some(token)) => token.login_id.map(|id| Some(id.as_str().to_owned())),
        Err(_) => None,
    }
}

/// The stored token of `server`, `None` when there is none.
///
/// # Errors
///
/// Returns [`Failure`] if the file is readable by others than its owner,
/// cannot be read, or does not parse.
pub fn read(layout: &Layout, server: &str) -> Result<Option<McpToken>, Failure> {
    let path = server_file(layout, server, "json");
    #[cfg(unix)]
    {
        if let Some(mode) = fs::unix_mode(&path)?
            && mode & 0o177 != 0
        {
            return Err(Failure::blocked(
                "mcp_tokens.insecure_mode",
                format!("{path} is not owner-only"),
            )
            .expected("mode 0600")
            .actual(format!("mode {:04o}", mode & 0o777)));
        }
    }
    let Some(text) = fs::read_text(&path)? else {
        return Ok(None);
    };
    // The serde message quotes the offending value, so only the position goes out.
    serde_json::from_str(&text).map(Some).map_err(|error| {
        Failure::blocked("mcp_tokens.unreadable", format!("could not parse {path}"))
            .expected("a token file written by `ivar mcp auth`")
            .actual(format!(
                "invalid JSON at line {} column {}",
                error.line(),
                error.column()
            ))
    })
}

/// Replace the stored token of `server`. Waits for a refresh in flight, so a
/// new login is never overwritten by the refresh it replaces.
///
/// # Errors
///
/// Returns [`Failure`] if the file cannot be locked or written.
pub fn write(layout: &Layout, server: &str, token: &McpToken) -> Result<(), Failure> {
    fs::ensure_dir(&layout.mcp_tokens_dir())?;
    let _lock = fs::lock_exclusive(&server_file(layout, server, "lock"))?;
    store(layout, server, token)
}

/// [`write`] for a caller that already holds the server's lock. A second
/// handle on the lock file would wait on the first for ever.
fn store(layout: &Layout, server: &str, token: &McpToken) -> Result<(), Failure> {
    let path = server_file(layout, server, "json");
    let json = serde_json::to_vec_pretty(token).map_err(|_| {
        Failure::failed(
            "mcp_tokens.unserialisable",
            format!("could not serialise {path}"),
        )
    })?;
    fs::write_sensitive_atomic(&path, &json)?;
    Ok(())
}

/// Delete the stored token of `server`; `true` when a file was deleted. Waits
/// for a refresh in flight, so the refresh cannot write the token back.
///
/// # Errors
///
/// Returns [`Failure`] if the file exists and cannot be locked or removed.
pub fn remove(layout: &Layout, server: &str) -> Result<bool, Failure> {
    let path = server_file(layout, server, "json");
    if !fs::exists(&path)? {
        return Ok(false);
    }
    let _lock = fs::lock_exclusive(&server_file(layout, server, "lock"))?;
    fs::remove_file(&path)?;
    Ok(true)
}

/// The credential state a stored token stands for at `now_s`, for the server now
/// declared at `server_url`.
#[must_use]
pub fn state(token: Option<&McpToken>, server_url: &str, now_s: f64) -> CredentialState {
    match token.filter(|token| token.server_url == server_url) {
        None => CredentialState::Missing,
        Some(token)
            if token.refresh_token.is_some() || token.expires_at.is_none_or(|at| at > now_s) =>
        {
            CredentialState::Authenticated
        }
        Some(_) => CredentialState::Expired,
    }
}

fn is_usable(token: &McpToken, rejected: Option<&str>, now_s: f64) -> bool {
    rejected != Some(token.access_token.as_str())
        && token
            .expires_at
            .is_none_or(|at| at - now_s >= EXPIRY_MARGIN_S)
}

/// [`read`], with a token issued for another URL read as none. `ivar.json` is
/// shared through git, so a changed `url` must not receive the old token.
fn read_issued_for(
    layout: &Layout,
    server: &str,
    server_url: &str,
) -> Result<Option<McpToken>, Failure> {
    Ok(read(layout, server)?.filter(|token| token.server_url == server_url))
}

/// An access token for `server`, refreshed through `refresh` when the stored
/// one is about to expire or equals `rejected`. Without a refresh token the
/// stored one is returned until it expires. `None` when there is no token, it
/// was issued for another `server_url`, or it is expired or was just marked
/// expired.
///
/// A token nothing can renew is stored as expired, so [`state`] stops calling
/// it authenticated and `ivar mcp auth` logs in again: a `rejected` one with no
/// refresh token, or one whose refresh failed with [`REFRESH_REJECTED`], which
/// also drops the refresh token. Any other failed refresh leaves the file as it
/// was and is returned as the error: a later call tries it again.
///
/// The lock is held across `refresh` and the file is read again inside it, so
/// concurrent callers spend a refresh token once.
///
/// # Errors
///
/// Returns [`Failure`] if the token file cannot be read, locked or written, and
/// the failure of `refresh` itself when its code is not [`REFRESH_REJECTED`].
pub fn usable_access_token(
    layout: &Layout,
    server: &str,
    server_url: &str,
    rejected: Option<&str>,
    now_s: f64,
    refresh: &dyn Fn(&McpToken) -> Result<Tokens, Failure>,
) -> Result<Option<String>, Failure> {
    let Some(token) = read_issued_for(layout, server, server_url)? else {
        return Ok(None);
    };
    if is_usable(&token, rejected, now_s) {
        return Ok(Some(token.access_token));
    }

    let _lock = fs::lock_exclusive(&server_file(layout, server, "lock"))?;
    let Some(mut token) = read_issued_for(layout, server, server_url)? else {
        return Ok(None);
    };
    if is_usable(&token, rejected, now_s) {
        return Ok(Some(token.access_token));
    }
    if token.refresh_token.is_none() {
        if rejected == Some(token.access_token.as_str()) {
            expire(layout, server, token)?;
            return Ok(None);
        }
        // Nothing to refresh with: the token serves until it actually expires.
        let alive = token.expires_at.is_none_or(|at| at > now_s);
        return Ok(alive.then_some(token.access_token));
    }
    let tokens = match refresh(&token) {
        Ok(tokens) => tokens,
        Err(failure) if failure.code == REFRESH_REJECTED => {
            expire(layout, server, token)?;
            return Ok(None);
        }
        Err(failure) => return Err(failure),
    };
    token.access_token = tokens.access_token;
    token.refresh_token = tokens.refresh_token.or(token.refresh_token);
    token.expires_at = tokens.expires_at;
    store(layout, server, &token)?;
    Ok(Some(token.access_token))
}

/// Store a token the server will not take or renew as expired, so [`state`]
/// asks for a new login. The caller holds the server's lock.
fn expire(layout: &Layout, server: &str, mut token: McpToken) -> Result<(), Failure> {
    token.refresh_token = None;
    token.expires_at = Some(0.0);
    store(layout, server, &token)
}

#[cfg(test)]
#[path = "../../tests/unit/store/mcp_tokens.rs"]
mod tests;
