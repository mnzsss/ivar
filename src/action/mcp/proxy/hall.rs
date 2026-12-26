//! The proxy of one hall: which server `ivar.json` declares under a name, the
//! token the hall holds for it, and this process's stdin and stdout.

use std::io::BufReader;
use std::sync::mpsc;

use super::{HealthSink, TokenSource, serve_with_health, stdin};
use crate::action::{Ctx, discover_hall, read_manifest};
use crate::error::{Failure, FixAction};
use crate::infra::clock;
use crate::infra::mcp_oauth::endpoint;
use crate::infra::mcp_upstream::HttpUpstream;
use crate::infra::oauth::{self, Tokens};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::mcp_health::{self, HealthOutcome, HealthSample};
use crate::store::mcp_tokens::{self, McpToken};

struct HallTokens<'a> {
    layout: &'a Layout,
    server: &'a str,
    /// The `url` `ivar.json` declares: a token issued for another one is not sent.
    url: &'a str,
    /// Whether `ivar.json` declares a login (`oauth` or `auth`) for the server.
    login: bool,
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

    fn login_required(&self) -> bool {
        self.login
    }
}

/// Where the outcome of a `tools/call` is kept: this hall's summary of the server.
struct HallHealth<'a> {
    layout: &'a Layout,
    server: &'a str,
    url: &'a str,
    digest: String,
    /// Whether `ivar.json` declares a login: then a generation is required.
    login: bool,
}

impl HealthSink for HallHealth<'_> {
    fn generation(&self) -> Option<Option<String>> {
        let generation = mcp_tokens::login_generation(self.layout, self.server, self.url)?;
        // A login with no identifier, or none at all, is no identity to trust.
        if self.login && generation.is_none() {
            return None;
        }
        Some(generation)
    }

    fn record(&self, generation: Option<String>, outcome: HealthOutcome) {
        // A summary that cannot be kept never reaches the protocol.
        let _ = mcp_health::record(
            self.layout,
            self.server,
            HealthSample {
                definition_digest: self.digest.clone(),
                login_id: generation,
                outcome,
                at: u64::try_from(clock::now_epoch_secs()).unwrap_or_default(),
            },
        );
    }
}

pub(crate) fn refresh(token: &McpToken) -> Result<Tokens, Failure> {
    let Some(refresh_token) = token.refresh_token.as_deref() else {
        return Err(Failure::failed(
            "mcp_proxy.no_refresh_token",
            "the stored token has no refresh token",
        ));
    };
    // A token stored by an older login may name an address no longer allowed.
    endpoint::require(&token.server_url, "token endpoint", &token.token_endpoint)?;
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
/// give the replies in flight [`stdin::GRACE`] to arrive; returns the exit
/// code. A stdio server replaces this process on Linux, so its code is its own;
/// elsewhere it is spawned and waited on, and its code returned.
pub(crate) fn proxy(ctx: &Ctx, server: &str) -> Result<u8, Failure> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let declared = manifest
        .mcp_servers()
        .iter()
        .find(|declared| declared.name == server)
        .cloned()
        .ok_or_else(|| unknown_server(&manifest, server))?;
    let Some(url) = declared.url.clone() else {
        // ponytail: a signal-killed child (non-Linux only) reports 1.
        let code = super::stdio::serve_stdio(&layout, &declared)?.unwrap_or(1);
        return Ok(u8::try_from(code).unwrap_or(1));
    };
    let login = declared.declares_login();
    let digest = mcp_health::definition_digest(&declared);
    let telemetry = manifest.context_telemetry();
    let server = server.to_owned();
    let (events, received) = mpsc::channel();
    let input = BufReader::new(stdin::watch(std::io::stdin(), events.clone()));
    // Not joined: returning ends the process, and a stream still open with it.
    std::thread::spawn(move || {
        let tokens = HallTokens {
            layout: &layout,
            server: &server,
            url: &url,
            login,
        };
        let upstream = HttpUpstream::new(&url);
        let health = HallHealth {
            layout: &layout,
            server: &server,
            url: &url,
            digest,
            login,
        };
        let sink: Option<&(dyn HealthSink + Sync)> = telemetry.then_some(&health);
        let served = serve_with_health(input, std::io::stdout(), &upstream, &tokens, &server, sink);
        let _ = events.send(stdin::Event::Served(served));
    });
    stdin::wait(&received, stdin::GRACE).map(|()| 0)
}

fn unknown_server(manifest: &Manifest, server: &str) -> Failure {
    let declared: Vec<&str> = manifest
        .mcp_servers()
        .iter()
        .map(|declared| declared.name.as_str())
        .collect();
    let known = if declared.is_empty() {
        "(none)".to_owned()
    } else {
        declared.join(", ")
    };
    Failure::blocked(
        "mcp_proxy.unknown_server",
        format!("`{server}` is not declared in ivar.json"),
    )
    .expected(format!("one of the declared servers: {known}"))
    .actual(format!("no server named `{server}`"))
    .fix(FixAction::safe("mcp.add", "Run `ivar mcp add <server>`."))
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/mcp/proxy/hall.rs"]
mod tests;
