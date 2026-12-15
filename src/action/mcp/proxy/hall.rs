//! The proxy of one hall: which server `ivar.json` declares under a name, the
//! token the hall holds for it, and this process's stdin and stdout.

use std::io::BufReader;
use std::sync::mpsc;

use super::{TokenSource, serve, stdin};
use crate::action::{Ctx, discover_hall, read_manifest};
use crate::error::{Failure, FixAction};
use crate::infra::clock;
use crate::infra::mcp_upstream::HttpUpstream;
use crate::infra::oauth::{self, Tokens};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::mcp_tokens::{self, McpToken};

struct HallTokens<'a> {
    layout: &'a Layout,
    server: &'a str,
    /// The `url` `ivar.json` declares: a token issued for another one is not sent.
    url: &'a str,
}

impl TokenSource for HallTokens<'_> {
    fn token(&self, rejected: Option<&str>) -> Result<Option<String>, Failure> {
        let now_s = clock::now_epoch_secs() as f64;
        mcp_tokens::usable_access_token(
            self.layout,
            self.server,
            self.url,
            rejected,
            now_s,
            &refresh,
        )
    }
}

pub(crate) fn refresh(token: &McpToken) -> Result<Tokens, Failure> {
    let Some(refresh_token) = token.refresh_token.as_deref() else {
        return Err(Failure::failed(
            "mcp_proxy.no_refresh_token",
            "the stored token has no refresh token",
        ));
    };
    oauth::refresh_tokens(
        &token.token_endpoint,
        refresh_token,
        &token.client_id,
        token.client_secret.as_deref(),
        token.auth_mode,
        token.resource.as_deref(),
    )
}

/// Serve `server` on this process's stdin and stdout until stdin closes, then
/// give the replies in flight [`stdin::GRACE`] to arrive.
pub(crate) fn proxy(ctx: &Ctx, server: &str) -> Result<(), Failure> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let url = manifest
        .mcp_servers()
        .iter()
        .find(|declared| declared.name == server && declared.is_proxied())
        .and_then(|declared| declared.url.clone())
        .ok_or_else(|| not_proxied(&manifest, server))?;
    let server = server.to_owned();
    let (events, received) = mpsc::channel();
    let input = BufReader::new(stdin::watch(std::io::stdin(), events.clone()));
    // Not joined: returning ends the process, and a stream still open with it.
    std::thread::spawn(move || {
        let tokens = HallTokens {
            layout: &layout,
            server: &server,
            url: &url,
        };
        let upstream = HttpUpstream::new(&url);
        let served = serve(input, std::io::stdout(), &upstream, &tokens, &server);
        let _ = events.send(stdin::Event::Served(served));
    });
    stdin::wait(&received, stdin::GRACE)
}

fn not_proxied(manifest: &Manifest, server: &str) -> Failure {
    let proxied: Vec<&str> = manifest
        .mcp_servers()
        .iter()
        .filter(|declared| declared.is_proxied())
        .map(|declared| declared.name.as_str())
        .collect();
    let known = if proxied.is_empty() {
        "(none)".to_owned()
    } else {
        proxied.join(", ")
    };
    Failure::blocked(
        "mcp_proxy.not_proxied",
        format!("`{server}` is not a proxied MCP server"),
    )
    .expected(format!("one of the proxied servers: {known}"))
    .actual(format!(
        "`{server}` is not declared with a `url` and an `oauth` block"
    ))
    .fix(FixAction::safe(
        "mcp.auth",
        "Run `ivar mcp auth <server>` on a declared HTTP server; the login records its `oauth` block.",
    ))
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/proxy/hall.rs"]
mod tests;
