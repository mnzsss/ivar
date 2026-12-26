//! `ivar mcp auth <server> --token-stdin`: keep a fixed key for an HTTP server
//! that takes `Authorization: Bearer <key>` and offers no OAuth login.
//!
//! The key is read from stdin, checked with one request and stored as the
//! hall's token of the server. It replaces whatever login or key was there.
//! Every listed provider's MCP config is rendered again, so each has the proxy
//! entry that serves the key. No output, warning or failure carries the key.

use std::io;

use crate::action::{Ctx, discover_hall, read_manifest};
use crate::error::{Failure, FixAction, Outcome, Report, Warning};
use crate::infra::mcp_key::KeyCheck;
use crate::infra::oauth::AuthMode;
use crate::infra::term::{self, Stream};
use crate::store::mcp_tokens::{self, LoginId, McpToken, validate_account_label};

use super::super::resolve_server;
use super::single::skipped_run;
use super::{AuthInput, AuthMethod, AuthOutcome, ProviderRun, provider_order, rematerialise_mcp};

/// The suggestion a failed login carries for a server that may take a key.
pub(super) fn key_hint(server: &str) -> FixAction {
    // Not `safe`: only a person holds the key.
    FixAction::unsafe_(
        "mcp.store_key",
        "If the server takes a fixed key instead of a login, store it: the command reads \
         the key from stdin.",
    )
    .command(format!("ivar mcp auth {server} --token-stdin"))
}

/// Everything on stdin, refused at once when stdin is a terminal: the key
/// would be echoed, and the command would seem to hang.
pub(super) fn read_stdin() -> Result<String, Failure> {
    if term::is_tty(Stream::Stdin) {
        return Err(Failure::blocked(
            "mcp.key_from_terminal",
            "`--token-stdin` reads the key from a pipe or a file, not from a terminal",
        )
        .expected("the key piped or redirected into the command"));
    }
    // The read error names no content: only that it was not UTF-8, or why.
    io::read_to_string(io::stdin())
        .map_err(|error| invalid_key(&format!("stdin could not be read: {error}")))
}

fn invalid_key(why: &str) -> Failure {
    Failure::blocked("mcp.key_invalid", format!("the key was not used: {why}"))
        .expected("one line of visible ASCII characters, with no space")
}

/// `raw` without its final line break, when what is left can be sent as a
/// bearer token.
pub(super) fn valid_key(raw: &str) -> Result<&str, Failure> {
    let key = raw
        .strip_suffix("\n")
        .map_or(raw, |line| line.strip_suffix('\r').unwrap_or(line));
    if key.is_empty() {
        return Err(invalid_key("it is empty"));
    }
    if !key.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Err(invalid_key(
            "it has a space, a second line or a character a header does not take",
        ));
    }
    Ok(key)
}

/// Read a key with `read`, judge it with `check` (given the server's URL and
/// the key) and store it unless the server refused it.
pub(super) fn store_key(
    ctx: &Ctx,
    input: &AuthInput,
    read: impl FnOnce() -> Result<String, Failure>,
    check: impl FnOnce(&str, &str) -> KeyCheck,
) -> Outcome<AuthOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let server = resolve_server(&manifest, &input.server)?;
    let name = server.name.as_str();
    let Some(url) = server.url.as_deref() else {
        return Err(Failure::blocked(
            "mcp.key_stdio",
            format!("`{name}` is a stdio server: it takes no key over HTTP"),
        )
        .expected("a server declared with a `url`"));
    };
    if let Some(label) = input.account_label.as_deref() {
        validate_account_label(label)?;
    }

    let raw = read()?;
    let key = valid_key(&raw)?;
    let unchecked = match check(url, key) {
        KeyCheck::Accepted => None,
        KeyCheck::Unchecked(why) => Some(why),
        KeyCheck::Refused(status) => {
            return Err(Failure::failed(
                "mcp.key_refused",
                format!("`{name}` refused the key: nothing was stored or replaced"),
            )
            .expected("a key the server accepts")
            .actual(format!("HTTP {status}")));
        }
    };
    let token = McpToken {
        server_url: url.to_owned(),
        token_endpoint: String::new(),
        resource: None,
        client_id: String::new(),
        client_secret: None,
        auth_mode: AuthMode::None,
        access_token: key.to_owned(),
        refresh_token: None,
        expires_at: None,
        account_label: input.account_label.clone(),
        login_id: Some(LoginId::generate()),
    };
    mcp_tokens::write(&layout, name, &token)?;

    let owners: Vec<_> = manifest.providers().config_owners().collect();
    let listed = provider_order(&owners);
    let runs = listed
        .iter()
        .map(|&provider| ProviderRun {
            auth_method: AuthMethod::StaticKey,
            ..skipped_run(provider)
        })
        .collect();
    let not_written = rematerialise_mcp(&layout, listed)?;
    let mut report = Report::new(AuthOutcome {
        server: name.to_owned(),
        runs,
    });
    for warning in not_written {
        report.warn(warning);
    }
    if let Some(why) = unchecked {
        report.warn(Warning::new(
            "mcp.key_unchecked",
            name,
            format!("the key was stored without being checked: {why}"),
        ));
    }
    Ok(report)
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/auth/key.rs"]
mod tests;
