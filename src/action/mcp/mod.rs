//! `ivar mcp` — declare, authenticate and inspect hall MCP servers.
//!
//! [`auth`]'s module doc explains the single login and why a registration is never reported as an authentication.

pub mod add;
pub mod auth;
pub(crate) mod context_inspect;
pub(crate) mod context_suggest;
pub mod edit;
pub(crate) mod explain;
pub mod groups;
pub(crate) mod output;
pub mod proxy;
pub mod remove;
pub mod status;

use crate::domain::mcp::{
    CredentialState, MCP_PRESETS, McpAuth, McpServerDef, McpValidationError, mcp_preset,
};
use crate::domain::provider::Provider;
use crate::error::{Failure, FixAction, Warning};
use crate::harness::config;
use crate::infra::clock;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::mcp_clients::{self, McpClient};
use crate::store::mcp_secrets::McpSecrets;
use crate::store::mcp_tokens;

pub(crate) fn resolve_server<'a>(
    manifest: &'a Manifest,
    name: &str,
) -> Result<&'a McpServerDef, Failure> {
    manifest
        .mcp_servers()
        .iter()
        .find(|server| server.name == name)
        .ok_or_else(|| {
            let declared: Vec<&str> = manifest
                .mcp_servers()
                .iter()
                .map(|server| server.name.as_str())
                .collect();
            let known = if declared.is_empty() {
                "(no servers declared in ivar.json's `mcp` array)".to_owned()
            } else {
                declared.join(", ")
            };
            Failure::blocked(
                "mcp.server_not_found",
                format!("no MCP server named `{name}` in ivar.json"),
            )
            .expected(format!("one of the declared servers: {known}"))
            .actual(format!("`{name}` is not declared"))
            .fix(FixAction::safe(
                "mcp.check_declared_servers",
                "Check the `mcp` array in ivar.json for the server's declared name.",
            ))
        })
}

/// The command that stores a fixed key for `server`.
pub(crate) fn key_command(server: &str) -> String {
    format!("ivar mcp auth {server} --token-stdin")
}

/// The commands that give `server` a token, backticked for a message. With no
/// declared login, nothing says whether it wants one or a key, so both are named.
pub(crate) fn auth_commands(server: &str, declares_login: bool) -> String {
    let login = format!("`ivar mcp auth {server}`");
    if declares_login {
        login
    } else {
        format!("{login} or `{}`", key_command(server))
    }
}

pub(crate) fn server_def(
    name: &str,
    url: Option<&str>,
    command: Option<&str>,
    args: &[String],
) -> Result<McpServerDef, Failure> {
    let def = match (url, command) {
        (_, Some(command)) => {
            let def = McpServerDef::new(name, "local").command(command);
            if args.is_empty() {
                def
            } else {
                def.args(args.to_vec())
            }
        }
        (Some(url), None) => McpServerDef::new(name, "http").url(url),
        (None, None) => match mcp_preset(name) {
            Some(preset) => McpServerDef::new(name, "http").url(preset.url),
            None => return Err(unknown_preset(name)),
        },
    };
    def.validate().map_err(|error| invalid_definition(&error))?;
    Ok(def)
}

/// OAuth metadata is written by `ivar mcp auth` after declaration, so it is
/// not part of what makes two definitions the same.
pub(crate) fn same_definition(a: &McpServerDef, b: &McpServerDef) -> bool {
    a.type_ == b.type_
        && a.url == b.url
        && a.command == b.command
        && a.args == b.args
        && a.env == b.env
}

/// Write the MCP config of every provider the hall lists. See [`materialise`].
pub(crate) fn materialise_all(layout: &Layout, manifest: &Manifest) -> (Vec<String>, Vec<Warning>) {
    materialise(layout, manifest, manifest.providers().config_owners())
}

/// Write the MCP config of each of `providers`. A file that cannot be written
/// never keeps the others from being written: it is a warning. Returns the
/// providers whose config now matches `manifest`, and those warnings.
pub(crate) fn materialise(
    layout: &Layout,
    manifest: &Manifest,
    providers: impl IntoIterator<Item = Provider>,
) -> (Vec<String>, Vec<Warning>) {
    let mut written = Vec::new();
    let mut warnings = Vec::new();
    for provider in providers {
        match config::materialise_mcp(
            &layout.mcp_config(&provider),
            provider,
            manifest.mcp_servers(),
            manifest.name(),
        ) {
            Ok(_) => written.push(provider.to_string()),
            Err(error) => warnings.push(not_written(provider, &error.into())),
        }
    }
    (written, warnings)
}

fn not_written(provider: Provider, failure: &Failure) -> Warning {
    let fix = failure
        .fix_actions
        .first()
        .map(|fix| format!(". {}", fix.what))
        .unwrap_or_default();
    Warning::new(
        "mcp.config_not_written",
        provider.to_string(),
        format!("{}{fix}", failure.what),
    )
}

/// The providers a human reads after "for:" or "from:".
pub(crate) fn describe_providers(providers: &[String]) -> String {
    if providers.is_empty() {
        "no provider".to_owned()
    } else {
        providers.join(", ")
    }
}

pub(crate) fn describe_target(url: Option<&str>, command: Option<&str>, args: &[String]) -> String {
    match (url, command) {
        (Some(url), _) => url.to_owned(),
        (None, Some(command)) => std::iter::once(command)
            .chain(args.iter().map(String::as_str))
            .collect::<Vec<_>>()
            .join(" "),
        (None, None) => String::new(),
    }
}

pub(crate) fn describe_def(def: &McpServerDef) -> String {
    format!(
        "type=`{}`, target=`{}`",
        def.type_,
        describe_target(
            def.url.as_deref(),
            def.command.as_deref(),
            def.args.as_deref().unwrap_or_default()
        )
    )
}

pub(crate) fn client_secret_env(server: &McpServerDef) -> Option<&String> {
    server.oauth.as_ref()?.client_secret_env.as_ref()
}

/// The credential state of `server`: its hall token, the same for every
/// provider, since every provider reaches it through `ivar mcp proxy`.
pub(crate) fn server_credential_state(layout: &Layout, server: &McpServerDef) -> CredentialState {
    let now = clock::now_epoch_secs() as f64;
    match mcp_tokens::read(layout, &server.name) {
        Ok(token) => mcp_tokens::state(
            token.as_ref(),
            server.url.as_deref().unwrap_or_default(),
            now,
        ),
        // An unreadable file is not a missing one; a new login replaces it.
        Err(_) => CredentialState::Unknown,
    }
}

/// The client secret `gone` referenced, when no `remaining` server shares it and it is stored.
pub(crate) fn orphan_secret(
    gone: &McpServerDef,
    remaining: &[McpServerDef],
    secrets: &McpSecrets,
) -> Option<String> {
    client_secret_env(gone)
        .filter(|var| !remaining.iter().any(|s| client_secret_env(s) == Some(*var)))
        .filter(|var| secrets.contains_key(var))
        .cloned()
}

/// Drop `server`'s `oauth` block from `ivar.json`, record that it needs OAuth
/// (`auth: oauth`, so the proxy still asks for a token), and write every
/// provider's config again.
pub(crate) fn drop_confidential_block(
    layout: &Layout,
    manifest: &Manifest,
    server: &str,
) -> Result<Manifest, Failure> {
    let servers = manifest
        .mcp_servers()
        .iter()
        .map(|existing| {
            let mut existing = existing.clone();
            if existing.name == server {
                existing.oauth = None;
                existing.auth = Some(McpAuth::Oauth);
            }
            existing
        })
        .collect();
    let updated = manifest.with_mcp_servers(servers)?;
    Manifest::write(layout, &updated)?;
    // The login or sync that called writes them all again, and reports.
    materialise_all(layout, &updated);
    Ok(updated)
}

/// Move one confidential client from `ivar.json` to this machine: write
/// `mcp-clients/<server>.json` unless this machine already has its own client
/// (that one wins and stays as it is), drop the block, and delete the
/// `mcp.env` line once no other server names it.
pub(crate) fn migrate_one(
    layout: &Layout,
    manifest: &Manifest,
    server: &str,
    var: &str,
    client: &McpClient,
) -> Result<Manifest, Failure> {
    if mcp_clients::read_for(layout, server, &client.server_url)?.is_none() {
        mcp_clients::write(layout, server, client)?;
    }
    let updated = drop_confidential_block(layout, manifest, server)?;
    let shared = updated
        .mcp_servers()
        .iter()
        .any(|s| client_secret_env(s).is_some_and(|v| v == var));
    if !shared {
        McpSecrets::read(layout)?.remove_and_write(layout, var)?;
    }
    Ok(updated)
}

/// Move every confidential client whose secret is on this machine (in the
/// environment or `.ivar/secrets/mcp.env`) out of `ivar.json`; returns the
/// updated manifest and the names of the servers moved. A client whose secret
/// is elsewhere stays: `ivar mcp auth` registers this machine's own.
///
/// # Errors
///
/// Returns [`Failure`] if a store or the manifest cannot be read or written;
/// servers moved before the failure stay moved.
pub(crate) fn migrate_confidential_clients(
    layout: &Layout,
    manifest: &Manifest,
) -> Result<(Manifest, Vec<String>), Failure> {
    let secrets = McpSecrets::read(layout)?;
    let mut manifest = manifest.clone();
    let mut migrated = Vec::new();
    for server in manifest.mcp_servers().to_vec() {
        let Some(oauth) = &server.oauth else {
            continue;
        };
        let Some(var) = &oauth.client_secret_env else {
            continue;
        };
        let Some(secret) = std::env::var(var)
            .ok()
            .or_else(|| secrets.get(var).map(str::to_owned))
        else {
            continue;
        };
        let client = McpClient {
            server_url: server.url.clone().unwrap_or_default(),
            client_id: oauth.client_id.clone(),
            client_secret: Some(secret),
            auth_mode: crate::infra::oauth::AuthMode::ClientSecretPost,
        };
        manifest = migrate_one(layout, &manifest, &server.name, var, &client)?;
        migrated.push(server.name);
    }
    Ok((manifest, migrated))
}

fn unknown_preset(name: &str) -> Failure {
    let preset_names: Vec<&str> = MCP_PRESETS.iter().map(|p| p.name).collect();
    Failure::blocked("mcp.unknown_preset", format!("unknown MCP preset `{name}`"))
        .expected(format!(
            "one of the known presets ({}) or pass `--url <URL>`",
            preset_names.join(", ")
        ))
        .actual(format!("`{name}` has no preset and no `--url` was given"))
        .fix(FixAction::safe(
            "mcp.use_preset_or_url",
            format!(
                "Run with a known preset, provide `--url`: `ivar mcp add {name} --url <URL>`, \
                 or provide `--command`: `ivar mcp add {name} --command <EXECUTABLE>`"
            ),
        ))
}

fn invalid_definition(error: &McpValidationError) -> Failure {
    Failure::blocked(
        "manifest.invalid_mcp_definition",
        format!("invalid MCP server definition: {error}"),
    )
    .expected("a valid definition: an `http` URL, or a `local` command")
    .actual(format!("validation failed: {error}"))
    .fix(FixAction::safe(
        "mcp.fix_definition",
        "Specify a valid HTTP URL with `--url`, or an executable with `--command`.",
    ))
}

pub(crate) fn resolve_provider(
    manifest: &Manifest,
    raw: Option<&str>,
) -> Result<Provider, Failure> {
    match raw {
        Some(value) => value.parse::<Provider>().map_err(Failure::from),
        None => Ok(manifest.providers().default_provider()),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/mcp/credential_state.rs"]
mod credential_state_tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/mcp/unwritten.rs"]
mod unwritten_tests;
