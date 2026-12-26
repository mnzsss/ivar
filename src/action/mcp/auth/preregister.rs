//! Step 2 of `ivar mcp auth`: pre-register an OAuth client when the
//! manifest's entry has no usable registration yet. See `auth/mod.rs`'s
//! module doc comment for how this fits into the login and the
//! secret-handoff contract (`R-SECRET-HANDOFF`).

use super::flow::FlowFailure;
use super::{Preregistration, rematerialise_mcp};
use crate::domain::mcp::{McpAuth, McpOauth, McpServerDef};
use crate::domain::provider::Provider;
use crate::error::{Failure, FixAction};
use crate::infra::figma;
use crate::infra::http_callback::{CIMD_CLIENT_ID, OAUTH_REDIRECT_URI};
use crate::infra::mcp_oauth::OAuthEndpoints;
use crate::infra::oauth::AuthMode;
use crate::infra::slack;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::mcp_clients::{self, McpClient};
use crate::store::mcp_secrets::McpSecrets;

/// The outcome of step 2.
pub(super) struct Preregistered {
    /// What step 2 did, for [`super::ProviderRun::preregistration`].
    pub(super) report: Preregistration,
    /// The OAuth `client_id`, when step 2 produced or resolved one.
    /// Needed by the internal OAuth flow to build the authorize URL and
    /// the token exchange request.
    pub(super) client_id: Option<String>,
    /// The client's secret, for the code exchange; `None` for a public client.
    pub(super) secret: Option<String>,
    /// The auth mode to use for token exchange.
    pub(super) auth_mode: AuthMode,
}

impl std::fmt::Debug for Preregistered {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Preregistered")
            .field("report", &self.report)
            .field("client_id", &self.client_id)
            .field("secret", &self.secret.as_ref().map(|_| "<redacted>"))
            .field("auth_mode", &self.auth_mode)
            .finish()
    }
}

impl Preregistered {
    fn not_needed() -> Self {
        Self {
            report: Preregistration::NotNeeded,
            client_id: None,
            secret: None,
            auth_mode: AuthMode::None,
        }
    }
}

const CLIENT_NAME: &str = "ivar";

/// Step 2: resolve the OAuth client, in this order: this machine's client in
/// `.ivar/secrets/mcp-clients/`, an `oauth` block already on the manifest
/// (when its secret is missing here, a client registered for this machine
/// instead), Slack's partner client, Figma's registrar, ivar's Client ID
/// Metadata Document when discovery says the server accepts one, then dynamic
/// client registration when discovery advertised a `registration_endpoint`.
/// Every other combination is [`Preregistration::NotNeeded`] — including a
/// server with no `url`.
///
/// A new public client is written back to `ivar.json` and re-materialised into
/// every listed provider's config before returning; a client issued with a
/// secret goes to `.ivar/secrets/mcp-clients/<server>.json` only.
pub(super) fn preregister_if_needed(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    server: &McpServerDef,
    endpoints: Option<&OAuthEndpoints>,
) -> Result<Preregistered, FlowFailure> {
    // This machine's own client wins over whatever the manifest names.
    let url = server.url.as_deref().unwrap_or_default();
    if let Some(local) = mcp_clients::read_for(layout, &server.name, url)? {
        return Ok(Preregistered {
            report: Preregistration::ReusedLocal,
            client_id: Some(local.client_id),
            secret: local.client_secret,
            auth_mode: local.auth_mode,
        });
    }

    if let Some(oauth) = &server.oauth {
        return manifest_client(layout, manifest, server, oauth, endpoints);
    }

    let Some(url) = server.url.as_deref() else {
        return Ok(Preregistered::not_needed());
    };
    let Some(host) = host_of(url) else {
        return Ok(Preregistered::not_needed());
    };

    // Slack accepts its partner app for Claude Code, a public client.
    if slack::is_slack(url) {
        persist_oauth(
            layout,
            manifest,
            provider,
            &server.name,
            &oauth_registration(slack::PARTNER_CLIENT_ID, endpoints),
        )?;
        return Ok(Preregistered {
            report: Preregistration::PartnerClient {
                client_id: slack::PARTNER_CLIENT_ID.to_owned(),
            },
            client_id: Some(slack::PARTNER_CLIENT_ID.to_owned()),
            secret: None,
            auth_mode: AuthMode::None,
        });
    }

    // Figma refuses a generic registration: its allowlist checks
    // `client_name`, so it gets its own registrar.
    let registered = if figma::needs_preregistration(host) {
        figma::register_client(OAUTH_REDIRECT_URI).map_err(FlowFailure::refusal)?
    } else if endpoints.is_some_and(|ep| ep.client_id_metadata_document_supported) {
        persist_oauth(
            layout,
            manifest,
            provider,
            &server.name,
            &oauth_registration(CIMD_CLIENT_ID, endpoints),
        )?;
        return Ok(Preregistered {
            report: Preregistration::MetadataDocument {
                client_id: CIMD_CLIENT_ID.to_owned(),
            },
            client_id: Some(CIMD_CLIENT_ID.to_owned()),
            secret: None,
            auth_mode: AuthMode::None,
        });
    } else {
        let Some(endpoint) = endpoints.and_then(|ep| ep.registration_endpoint.as_deref()) else {
            return Ok(Preregistered::not_needed());
        };
        crate::infra::mcp_oauth::register_client(endpoint, OAUTH_REDIRECT_URI, CLIENT_NAME)
            .map_err(FlowFailure::refusal)?
    };

    // A client issued with a secret is this machine's (`R-LOCAL-CLIENT`);
    // only a public one is shared through `ivar.json` (`R-PUBLIC-SHARED`).
    if registered.client_secret.is_some() {
        let kept = keep_local(layout, server, registered)?;
        crate::action::mcp::drop_confidential_block(layout, manifest, &server.name)?;
        return Ok(kept);
    }
    persist_oauth(
        layout,
        manifest,
        provider,
        &server.name,
        &oauth_registration(&registered.client_id, endpoints),
    )?;

    Ok(Preregistered {
        report: Preregistration::Registered {
            client_id: registered.client_id.clone(),
        },
        client_id: Some(registered.client_id),
        secret: None,
        auth_mode: AuthMode::None,
    })
}

/// The manifest's own client. A usable registration is skipped outright, never
/// re-registered (`R-IDEMPOTENT`): a second run must leave a working
/// registration alone. The secret comes from the environment or the local store.
fn manifest_client(
    layout: &Layout,
    manifest: &Manifest,
    server: &McpServerDef,
    oauth: &McpOauth,
    endpoints: Option<&OAuthEndpoints>,
) -> Result<Preregistered, FlowFailure> {
    let Some(var) = &oauth.client_secret_env else {
        return Ok(Preregistered {
            report: Preregistration::Skipped,
            client_id: Some(oauth.client_id.clone()),
            secret: None,
            auth_mode: AuthMode::None,
        });
    };
    if let Some(val) = resolve_secret(layout, var, std::env::var(var).ok())? {
        // The secret is here, so the client is this machine's: it leaves
        // `ivar.json` for `.ivar/secrets/mcp-clients/` (`R-MIGRATE`).
        let client = McpClient {
            server_url: server.url.clone().unwrap_or_default(),
            client_id: oauth.client_id.clone(),
            client_secret: Some(val.clone()),
            auth_mode: AuthMode::ClientSecretPost,
        };
        crate::action::mcp::migrate_one(layout, manifest, &server.name, var, &client)?;
        return Ok(Preregistered {
            report: Preregistration::Migrated,
            client_id: Some(client.client_id),
            secret: Some(val),
            auth_mode: AuthMode::ClientSecretPost,
        });
    }
    // The manifest's client belongs to whoever registered it: this
    // machine gets its own (`R-REGISTER-ON-MISSING`).
    register_local(layout, server, endpoints)
}

fn persist_oauth(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    server_name: &str,
    oauth: &McpOauth,
) -> Result<(), Failure> {
    let updated_servers: Vec<McpServerDef> = manifest
        .mcp_servers()
        .iter()
        .map(|existing| {
            if existing.name == server_name {
                existing.clone().oauth(oauth.clone())
            } else {
                existing.clone()
            }
        })
        .collect();
    let updated_manifest = manifest.with_mcp_servers(updated_servers)?;
    Manifest::write(layout, &updated_manifest)?;
    // Every listed provider, not only the flow's: a login killed before it
    // ends must not leave the others on the HTTP entry. `provider` is chained
    // for a caller whose provider the hall does not list.
    let listed = updated_manifest.providers().config_owners();
    // A file that could not be written is reported when the login ends.
    rematerialise_mcp(layout, listed.chain([provider])).map(drop)
}

/// The `McpOauth` a fresh registration writes to `ivar.json`.
///
/// The endpoint metadata comes from discovery, which ran before this call and
/// carries what the *server* published — never a constant. `resource` is
/// optional at the source (RFC 8707 is not universal), so it is written only
/// when the metadata carried one; `token_url` is what makes omp's native
/// refresh work, so its absence means the caller skipped discovery entirely.
fn oauth_registration(client_id: &str, endpoints: Option<&OAuthEndpoints>) -> McpOauth {
    let mut oauth = McpOauth::public(client_id);
    if let Some(ep) = endpoints {
        oauth = oauth.token_url(&ep.token_endpoint);
        if let Some(res) = &ep.resource {
            oauth = oauth.resource(res);
        }
    }
    oauth
}

/// Resolve a registered OAuth client secret from the caller's environment first
/// and then from `.ivar/secrets/mcp.env`; `None` when neither has it. Nothing
/// is written: a secret found here moves to `mcp-clients/` right after.
fn resolve_secret(
    layout: &Layout,
    var: &str,
    env_value: Option<String>,
) -> Result<Option<String>, Failure> {
    match env_value {
        Some(value) => Ok(Some(value)),
        None => Ok(McpSecrets::read(layout)?.get(var).map(str::to_owned)),
    }
}

/// Register a client for this machine and keep it in
/// `.ivar/secrets/mcp-clients/`, leaving `ivar.json` alone. Figma gets its own
/// registrar; every other server needs a discovered `registration_endpoint`.
/// CIMD and Slack's partner client are public, so they never apply here.
pub(super) fn register_local(
    layout: &Layout,
    server: &McpServerDef,
    endpoints: Option<&OAuthEndpoints>,
) -> Result<Preregistered, FlowFailure> {
    let host = server.url.as_deref().and_then(host_of);
    let registered = if host.is_some_and(figma::needs_preregistration) {
        figma::register_client(OAUTH_REDIRECT_URI).map_err(FlowFailure::refusal)?
    } else {
        let Some(endpoint) = endpoints.and_then(|ep| ep.registration_endpoint.as_deref()) else {
            return Err(FlowFailure::refusal(no_registration_endpoint(
                layout, server,
            )?));
        };
        crate::infra::mcp_oauth::register_client(endpoint, OAUTH_REDIRECT_URI, CLIENT_NAME)
            .map_err(FlowFailure::refusal)?
    };
    Ok(keep_local(layout, server, registered)?)
}

/// Keep a registered client in `.ivar/secrets/mcp-clients/`.
fn keep_local(
    layout: &Layout,
    server: &McpServerDef,
    registered: crate::infra::mcp_oauth::ClientInfo,
) -> Result<Preregistered, Failure> {
    let client = McpClient {
        server_url: server.url.clone().unwrap_or_default(),
        auth_mode: registered.auth_mode(),
        client_id: registered.client_id,
        client_secret: registered.client_secret,
    };
    mcp_clients::write(layout, &server.name, &client)?;
    Ok(Preregistered {
        report: Preregistration::RegisteredLocally,
        client_id: Some(client.client_id),
        secret: client.client_secret,
        auth_mode: client.auth_mode,
    })
}

/// The fix names what to change: this machine's client when the server
/// refused it (after a migration, with no `oauth` block left to fall back on,
/// the server's operator), else the `oauth` block's secret variable, else the
/// server's `oauth` block.
fn no_registration_endpoint(layout: &Layout, server: &McpServerDef) -> Result<Failure, Failure> {
    let name = &server.name;
    let url = server.url.as_deref().unwrap_or_default();
    let var = server
        .oauth
        .as_ref()
        .and_then(|oauth| oauth.client_secret_env.as_deref());
    let file = format!(
        ".ivar/secrets/mcp-clients/{}.json",
        crate::infra::url::encode_component(name, false)
    );
    let local = mcp_clients::read_for(layout, name, url)?.is_some();
    let fix = if local && server.oauth.is_none() && server.auth == Some(McpAuth::Oauth) {
        format!(
            "the server refused this machine's client `{file}` and offers no client \
             registration: ask its operator for a client."
        )
    } else if local {
        format!("delete `{file}`, which the server refused, then run `ivar mcp auth {name}` again.")
    } else if let Some(var) = var {
        format!(
            "set `{var}` to the secret of `{name}`'s `oauth` client in the environment or \
             `.ivar/secrets/mcp.env`, then run `ivar mcp auth {name}` again."
        )
    } else {
        format!(
            "get a client for this machine from the server's operator, declare it as \
             `{name}`'s `oauth` block in `ivar.json` with its secret in \
             `.ivar/secrets/mcp.env`, then run `ivar mcp auth {name}` again."
        )
    };
    Ok(Failure::blocked(
        "mcp.no_registration_endpoint",
        format!("`{name}`'s authorization server offers no client registration"),
    )
    .expected("a `registration_endpoint` in the server's OAuth metadata")
    .actual("no `registration_endpoint`")
    .fix(FixAction::safe("mcp.export_client_secret", fix)))
}

/// The host portion of a URL: scheme, userinfo, port, path, query and
/// fragment stripped. `None` when `url` has no authority or cannot be
/// parsed.
pub(super) fn host_of(url: &str) -> Option<&str> {
    let authority = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = authority.split(['/', '?', '#']).next()?;
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    Some(host.split(':').next().unwrap_or(host))
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/auth/preregister.rs"]
mod tests;
