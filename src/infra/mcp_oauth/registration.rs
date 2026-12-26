//! Dynamic client registration (RFC 7591), the one request of `ivar mcp auth`
//! that asks a server for a client.
//!
//! This module reaches into `ureq` — the network boundary. It sends only to
//! the registration endpoint of the server the person ran `ivar mcp auth` for.

use std::time::Duration;

use super::fetch::{Deadline, read_response};
use crate::error::Failure;
use crate::infra::oauth::{AuthMode, error_code};

/// How long a registration may take.
pub(crate) const REGISTRATION_TIMEOUT: Duration = Duration::from_secs(30);

/// A registered OAuth client, as dynamic client registration returns it.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct ClientInfo {
    pub client_id: String,
    pub client_secret: Option<String>,
    pub client_secret_expires_at: Option<i64>,
    #[serde(default)]
    pub token_endpoint_auth_method: Option<String>,
}

impl ClientInfo {
    /// The token-endpoint auth mode to use for this registration.
    ///
    /// Figma echoes back the `token_endpoint_auth_method: "none"` it was sent
    /// while still issuing a `client_secret`, and its token endpoint then
    /// rejects an exchange that omits it with `Client secret is required`
    /// (measured 2026-08-26). A registration carrying a secret is a
    /// confidential client, so `none` plus a secret means `client_secret_post`.
    pub fn auth_mode(&self) -> AuthMode {
        match self.token_endpoint_auth_method.as_deref() {
            Some("client_secret_post") => AuthMode::ClientSecretPost,
            Some("client_secret_basic") => AuthMode::ClientSecretBasic,
            _ if self.client_secret.is_some() => AuthMode::ClientSecretPost,
            _ => AuthMode::None,
        }
    }
}

/// Register an OAuth client at `registration_endpoint` (RFC 7591).
///
/// The endpoint is what the authorization server advertised in its RFC 8414
/// metadata — never a constant, and never a caller-supplied URL. A
/// registration is not an authentication: it only obtains a `client_id`.
///
/// # Errors
///
/// Returns [`Failure`] if the request cannot be encoded or fails, gets no
/// answer within [`REGISTRATION_TIMEOUT`], or the response cannot be read.
pub fn register_client(
    registration_endpoint: &str,
    redirect_uri: &str,
    client_name: &str,
) -> Result<ClientInfo, Failure> {
    register_client_within(
        registration_endpoint,
        redirect_uri,
        client_name,
        REGISTRATION_TIMEOUT,
    )
}

/// [`register_client`] with the time limit passed in.
fn register_client_within(
    registration_endpoint: &str,
    redirect_uri: &str,
    client_name: &str,
    budget: Duration,
) -> Result<ClientInfo, Failure> {
    let body = serde_json::json!({
        "client_name": client_name,
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let body = serde_json::to_string(&body).map_err(|e| {
        Failure::failed(
            "mcp_oauth.register_client_encode",
            format!("could not encode registration request: {e}"),
        )
    })?;

    let target = registration_endpoint.to_owned();
    let (status, body) = Deadline::after(budget)
        .send(move |left| {
            let response = ureq::post(&target)
                .config()
                .http_status_as_error(false)
                .timeout_global(Some(left))
                // A redirect could move the answer to a plaintext address.
                .max_redirects(0)
                .build()
                .header("Content-Type", "application/json")
                .send(body)?;
            read_response(response)
        })
        .map_err(|why| {
            Failure::failed(
                "mcp_oauth.register_client",
                format!("could not register OAuth client: {why}"),
            )
            .expected("the registration endpoint to accept the request")
            .actual(format!("HTTP error: {why}"))
        })?;

    if !status.is_success() {
        return Err(Failure::failed(
            "mcp_oauth.register_client_http",
            format!(
                "the registration endpoint returned {status}: {}",
                error_code(&body)
            ),
        )
        .expected("HTTP 2xx"));
    }
    parse_registration_response(&body)
}

/// Parse an RFC 7591 registration response. Pure: no network, so the
/// public/confidential decision is unit-testable offline.
pub(crate) fn parse_registration_response(body: &str) -> Result<ClientInfo, Failure> {
    // The body and the serde message can both quote a client secret.
    serde_json::from_str(body).map_err(|e| {
        Failure::failed(
            "mcp_oauth.register_client_parse",
            format!(
                "could not parse registration response at line {} column {}",
                e.line(),
                e.column()
            ),
        )
        .expected("a JSON object with client_id")
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/infra/mcp_oauth/registration.rs"]
mod tests;
