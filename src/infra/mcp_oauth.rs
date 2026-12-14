//! MCP OAuth metadata discovery (RFC 9728, RFC 8414) and dynamic client
//! registration (RFC 7591).
//!
//! This is the vendor-neutral half of what `infra::figma` used to hold. A
//! server's 401 names its resource metadata; that names an authorization
//! server; that publishes the concrete endpoints. Nothing here knows which
//! server it is talking to.
//!
//! # Module boundaries
//!
//! `infra` may import [`crate::error`] and nothing else from this crate.
//! This module reaches into `ureq` — the network boundary.

use std::io::Read;

use crate::error::Failure;
use crate::infra::oauth::{AuthMode, error_code};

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

/// Read a response body into a String using the ureq 3.x Response API.
pub(crate) fn read_body<T: Read>(mut reader: T) -> Result<String, Failure> {
    let mut buf = String::new();
    reader.read_to_string(&mut buf).map_err(|e| {
        Failure::failed(
            "mcp_oauth.read_body",
            format!("could not read response body: {e}"),
        )
    })?;
    Ok(buf)
}

// ---------------------------------------------------------------------------
// OAuth metadata discovery (RFC 9728 / RFC 8414)
// ---------------------------------------------------------------------------

/// What discovery found. A server that serves `initialize` without a
/// challenge is not a failure to authenticate — it is a server that needs no
/// authentication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiscoveryOutcome {
    Endpoints(OAuthEndpoints),
    NoAuthRequired,
}

/// Discovered OAuth authorization and token endpoints for an MCP server.
///
/// `resource` and the three scope sources are optional — included when the
/// server's metadata provides them, absent otherwise. No secrets or tokens
/// appear in this struct or its `Debug` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthEndpoints {
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub resource: Option<String>,
    /// The authorization server's `scopes_supported`.
    pub scopes_supported: Option<Vec<String>>,
    /// The `scope` parameter of the server's `WWW-Authenticate` challenge.
    pub challenge_scope: Option<String>,
    /// The protected-resource metadata's `scopes_supported`.
    pub resource_scopes: Option<Vec<String>>,
    /// The RFC 7591 dynamic client registration endpoint, when the
    /// authorization server advertises one.
    pub registration_endpoint: Option<String>,
    /// Whether the authorization server accepts an HTTPS URL to a Client ID
    /// Metadata Document as `client_id`, with no registration.
    pub client_id_metadata_document_supported: bool,
}

/// Resource metadata as described by RFC 9728 (`.well-known/oauth-protected-resource`).
#[derive(serde::Deserialize)]
struct ResourceMetadata {
    authorization_servers: Vec<String>,
    #[serde(default)]
    resource: Option<String>,
    #[serde(default)]
    scopes_supported: Option<Vec<String>>,
}

/// Authorization server metadata as described by RFC 8414.
#[derive(serde::Deserialize)]
struct AuthorizationServerMetadata {
    authorization_endpoint: String,
    token_endpoint: String,
    #[serde(default)]
    scopes_supported: Option<Vec<String>>,
    #[serde(default)]
    registration_endpoint: Option<String>,
    #[serde(default)]
    client_id_metadata_document_supported: bool,
}

/// The value of the `name` parameter of a `WWW-Authenticate` challenge,
/// unquoted. A comma inside a quoted value does not end the parameter.
fn challenge_param(header: &str, name: &str) -> Option<String> {
    // Split the scheme from parameters: "Bearer realm=..., resource_metadata=..."
    let params = header
        .trim()
        .split_once(char::is_whitespace)
        .map_or("", |(_, p)| p);
    let mut quoted = false;
    params
        .split(move |c: char| {
            quoted ^= c == '"';
            c == ',' && !quoted
        })
        .find_map(|param| {
            let value = param.trim().strip_prefix(name)?.strip_prefix('=')?.trim();
            let unquoted = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'));
            Some(unquoted.unwrap_or(value).to_owned())
        })
}

/// The `resource_metadata` URL of a `WWW-Authenticate` challenge.
pub(crate) fn parse_www_authenticate_resource_metadata(header: &str) -> Option<String> {
    challenge_param(header, "resource_metadata")
}

/// `url` split into its origin and its path, without query, fragment or
/// trailing slash.
fn split_origin(url: &str) -> (String, &str) {
    let (scheme, rest) = url.split_once("://").unwrap_or(("https", url));
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    let rest = rest.trim_end_matches('/');
    let (authority, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    (format!("{scheme}://{authority}"), path)
}

/// Where an issuer may publish its metadata, in the order to try them: the
/// RFC 8414 §3.1 location (well-known inserted before the path), the OpenID
/// Connect one, and the well-known suffixed to the path.
pub(crate) fn authorization_metadata_urls(issuer: &str) -> Vec<String> {
    let (origin, path) = split_origin(issuer);
    let base = issuer.trim_end_matches('/');
    let mut urls = vec![
        format!("{origin}/.well-known/oauth-authorization-server{path}"),
        format!("{base}/.well-known/openid-configuration"),
    ];
    let suffixed = format!("{base}/.well-known/oauth-authorization-server");
    if !urls.contains(&suffixed) {
        urls.push(suffixed);
    }
    urls
}

/// Where a resource publishes its metadata when its challenge does not say
/// (RFC 9728 §3.1): for its path, then for its origin.
fn resource_metadata_urls(server_url: &str) -> Vec<String> {
    let (origin, path) = split_origin(server_url);
    let root = format!("{origin}/.well-known/oauth-protected-resource");
    if path.is_empty() {
        vec![root]
    } else {
        vec![format!("{root}{path}"), root]
    }
}

/// What a resource metadata document gives the flow:
/// `(issuer, resource, scopes_supported)`.
pub(crate) type ResourceParts = (String, Option<String>, Option<Vec<String>>);

/// Parse the resource metadata JSON to extract the first authorization server
/// issuer URL, the resource identifier and the resource's scopes.
///
/// Fails when the `authorization_servers` array is absent or empty.
pub(crate) fn parse_resource_metadata(json_str: &str) -> Result<ResourceParts, Failure> {
    let meta: ResourceMetadata = serde_json::from_str(json_str).map_err(|e| {
        Failure::failed(
            "mcp_oauth.resource_metadata_parse",
            format!("could not parse resource metadata: {e}"),
        )
        .expected("JSON with an authorization_servers array")
        .actual("invalid resource metadata JSON")
    })?;

    let issuer = meta
        .authorization_servers
        .into_iter()
        .next()
        .ok_or_else(|| {
            Failure::failed(
                "mcp_oauth.resource_metadata_no_authorization_server",
                "resource metadata has no authorization servers",
            )
            .expected("a non-empty authorization_servers array")
            .actual("authorization_servers is empty or absent")
        })?;

    Ok((issuer, meta.resource, meta.scopes_supported))
}

/// Parse authorization server metadata JSON (RFC 8414) to extract the
/// endpoints needed for the OAuth flow.
///
/// Fails when required fields (`authorization_endpoint`, `token_endpoint`)
/// are absent.
pub(crate) fn parse_authorization_metadata(json_str: &str) -> Result<OAuthEndpoints, Failure> {
    let meta: AuthorizationServerMetadata = serde_json::from_str(json_str).map_err(|e| {
        Failure::failed(
            "mcp_oauth.auth_metadata_parse",
            format!("could not parse authorization server metadata: {e}"),
        )
        .expected("JSON with authorization_endpoint and token_endpoint")
        .actual("invalid authorization server metadata JSON")
    })?;

    Ok(OAuthEndpoints {
        authorization_endpoint: meta.authorization_endpoint,
        token_endpoint: meta.token_endpoint,
        resource: None,
        scopes_supported: meta.scopes_supported,
        challenge_scope: None,
        resource_scopes: None,
        registration_endpoint: meta.registration_endpoint,
        client_id_metadata_document_supported: meta.client_id_metadata_document_supported,
    })
}

/// GET `url`: the body of a 200, `None` for a URL that holds no document. A
/// 429 or a 5xx does not say whether one is there, so it fails.
fn get_ok(url: &str) -> Result<Option<String>, Failure> {
    let response = ureq::get(url)
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(|e| {
            Failure::failed(
                "mcp_oauth.discover_metadata",
                format!("could not fetch OAuth metadata: {e}"),
            )
            .expected("the metadata endpoint to respond")
        })?;
    let status = response.status();
    if status.as_u16() == 429 || status.is_server_error() {
        return Err(Failure::failed(
            "mcp_oauth.discover_metadata",
            format!("could not read OAuth metadata: HTTP {status}"),
        )
        .expected("the metadata, or a 404")
        .actual(format!("HTTP {status} from {url}")));
    }
    if status.as_u16() != 200 {
        return Ok(None);
    }
    read_body(response.into_body().as_reader()).map(Some)
}

/// The first of `urls` that answers 200 with a body `parse` accepts. When
/// none does, a URL that could not be read says why, else the first rejected
/// body; `None` if no URL holds a document.
fn first_metadata<T>(
    urls: &[String],
    fetch: &dyn Fn(&str) -> Result<Option<String>, Failure>,
    parse: impl Fn(&str) -> Result<T, Failure>,
) -> Result<Option<T>, Failure> {
    let (mut unread, mut rejected) = (None, None);
    for url in urls {
        match fetch(url) {
            Ok(Some(body)) => match parse(&body) {
                Ok(metadata) => return Ok(Some(metadata)),
                Err(failure) => rejected = rejected.or(Some(failure)),
            },
            Ok(None) => {}
            Err(failure) => unread = unread.or(Some(failure)),
        }
    }
    unread.or(rejected).map_or(Ok(None), Err)
}

/// Everything discovery does after the 401, with the GETs passed in: find the
/// resource metadata the `challenge` points at, then its issuer's metadata.
fn endpoints_from_challenge(
    server_url: &str,
    challenge: &str,
    fetch: &dyn Fn(&str) -> Result<Option<String>, Failure>,
) -> Result<OAuthEndpoints, Failure> {
    let resource_urls = parse_www_authenticate_resource_metadata(challenge)
        .map_or_else(|| resource_metadata_urls(server_url), |url| vec![url]);
    let (issuer, resource, resource_scopes) =
        first_metadata(&resource_urls, fetch, parse_resource_metadata)?.ok_or_else(|| {
            Failure::failed(
                "mcp_oauth.discover_resource_metadata",
                "the server publishes no protected resource metadata",
            )
            .expected("resource metadata with an authorization_servers array")
            .actual(format!("no 200 from {}", resource_urls.join(", ")))
        })?;

    let issuer_urls = authorization_metadata_urls(&issuer);
    let mut endpoints = first_metadata(&issuer_urls, fetch, parse_authorization_metadata)?
        .ok_or_else(|| {
            Failure::failed(
                "mcp_oauth.discover_auth_metadata",
                "the authorization server publishes no metadata",
            )
            .expected("authorization server metadata")
            .actual(format!("no 200 from {}", issuer_urls.join(", ")))
        })?;
    endpoints.resource = resource;
    endpoints.resource_scopes = resource_scopes;
    endpoints.challenge_scope = challenge_param(challenge, "scope");
    Ok(endpoints)
}

/// Discover OAuth authorization and token endpoints for an MCP server.
///
/// The discovery follows the MCP OAuth flow (RFC 9728):
/// 1. POST `initialize` to the server URL; expect a 401, whose
///    `WWW-Authenticate` challenge may name the `resource_metadata` URL and
///    a `scope`.
/// 2. GET the resource metadata, at that URL or at the resource's well-known
///    locations; extract the first authorization server and the scopes.
/// 3. GET the authorization server's metadata from the first of
///    [`authorization_metadata_urls`]; extract the endpoints.
///
/// No secrets, tokens, or codes appear in errors or their `actual` fields.
///
/// # Errors
///
/// Returns [`Failure`] if any step's request fails, the server
/// returns an unexpected status, or a required header/field is
/// missing from a response.
pub fn discover_oauth_endpoints(server_url: &str) -> Result<DiscoveryOutcome, Failure> {
    // Step 1: POST to the server URL to trigger the 401 challenge.
    // The MCP Server expects a POST request (JSON-RPC initialize) to initiate
    // the stream/connection, and will respond with 401 + WWW-Authenticate.
    let request_body = serde_json::to_string(&serde_json::json!({
        "jsonrpc": "2.0",
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {
                "name": "ivar",
                "version": "0.8.0"
            }
        },
        "id": 1
    }))
    .map_err(|e| {
        Failure::failed(
            "mcp_oauth.discover_server_encode",
            format!("could not encode initialize request: {e}"),
        )
    })?;

    let response = ureq::post(server_url)
        .config()
        .http_status_as_error(false)
        .build()
        .header("Content-Type", "application/json")
        // MCP Streamable HTTP: a server may answer 406 unless the client
        // accepts both content types. Cloudflare's servers do.
        .header("Accept", "application/json, text/event-stream")
        .send(request_body)
        .map_err(|e| {
            Failure::failed(
                "mcp_oauth.discover_server",
                format!("could not reach MCP server: {e}"),
            )
            .expected("the MCP server to respond")
            .actual(format!("HTTP transport error: {e}"))
        })?;

    let status = response.status();
    if status.is_success() {
        return Ok(DiscoveryOutcome::NoAuthRequired);
    }
    if status.as_u16() != 401 {
        return Err(Failure::failed(
            "mcp_oauth.discover_unexpected_status",
            format!("MCP server returned {status} instead of 401"),
        )
        .expected("HTTP 401 with WWW-Authenticate, or a 2xx needing no auth")
        .actual(format!("HTTP {status}")));
    }

    // A 401 without the header, or without `resource_metadata` in it, is
    // answered by the resource's well-known locations.
    let challenge = response
        .headers()
        .get("www-authenticate")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    endpoints_from_challenge(server_url, challenge, &get_ok).map(DiscoveryOutcome::Endpoints)
}

/// Discovery for a server that served `initialize` with no challenge and is
/// known to want a login all the same: the metadata at its well-known
/// locations.
///
/// # Errors
///
/// Returns [`Failure`] if the resource or its issuer publishes no usable
/// metadata.
pub fn discover_unchallenged_endpoints(server_url: &str) -> Result<OAuthEndpoints, Failure> {
    endpoints_from_challenge(server_url, "", &get_ok)
}

/// Register an OAuth client at `registration_endpoint` (RFC 7591).
///
/// The endpoint is what the authorization server advertised in its RFC 8414
/// metadata — never a constant, and never a caller-supplied URL. A
/// registration is not an authentication: it only obtains a `client_id`.
///
/// # Errors
///
/// Returns [`Failure`] if the request cannot be encoded or fails, or
/// the response cannot be read.
pub fn register_client(
    registration_endpoint: &str,
    redirect_uri: &str,
    client_name: &str,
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

    let response = ureq::post(registration_endpoint)
        .config()
        .http_status_as_error(false)
        .build()
        .header("Content-Type", "application/json")
        .send(body)
        .map_err(|e| {
            Failure::failed(
                "mcp_oauth.register_client",
                format!("could not register OAuth client: {e}"),
            )
            .expected("the registration endpoint to accept the request")
            .actual(format!("HTTP error: {e}"))
        })?;

    let status = response.status();
    let body = read_body(response.into_body().as_reader())?;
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
#[path = "../../tests/unit/infra/mcp_oauth.rs"]
mod tests;
