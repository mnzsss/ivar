//! Request capture at launch (ADR-0018): decide whether a launch captures,
//! refuse one that cannot, and point the agent at the proxy.
//!
//! Every launch decides again from inputs the view dir cannot write: the
//! `--capture` flag of the current `session start`, and `.ivar/local.json`.
//! The session record only carries `capture_requested`, the flag given at
//! `start`, so a later `ivar session sandbox` launch can honour it. The record
//! never chooses the upstream.
//!
//! The per-launch token is a secret path prefix: the agent's base URL is
//! `http://127.0.0.1:<port>/<token>`, and the proxy answers nothing else. It
//! lives in memory and in the agent's env or argv, never on disk.

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::name::SessionId;
use crate::domain::provider::Provider;
use crate::error::{Failure, FixAction, Warning};
use crate::infra::capture_proxy::{Bound, Proxy, Upstream};
use crate::infra::proc::Command;
use crate::store::layout::Layout;
use crate::store::local_overlay::{self, CodexUpstream};

/// The env var whose presence marks a launch made by the interactive TUI: its
/// capture line was already printed, and the launcher must not draw another
/// inside the agent's terminal.
pub(crate) const ANNOUNCED_ENV: &str = "IVAR_REQUEST_CAPTURE_ANNOUNCED";

/// Whether a provider's requests can be captured.
pub(crate) const fn supports(provider: Provider) -> bool {
    matches!(provider, Provider::ClaudeCode | Provider::Codex)
}

/// What a launch decided about capture.
#[derive(Debug)]
pub(crate) struct Decision {
    /// The upstream to forward to; `None` when this launch does not capture.
    pub upstream: Option<Upstream>,
    pub warnings: Vec<Warning>,
}

/// Decide whether this launch captures. `requested` is the `--capture` of the
/// current `start`, or the one recorded by an earlier `start`.
///
/// # Errors
///
/// A blocked [`Failure`] when capture is requested for a provider that cannot
/// capture, or when `.ivar/local.json` cannot be read.
pub(crate) fn resolve(
    layout: &Layout,
    provider: Provider,
    requested: bool,
) -> Result<Decision, Failure> {
    let setting = local_overlay::read_request_capture(layout)?;
    let mut warnings = Vec::new();
    if !supports(provider) {
        if requested {
            return Err(unsupported(provider));
        }
        if setting.enabled {
            warnings.push(Warning::new(
                "session.capture_ignored",
                provider.id(),
                format!(
                    "`context.capture` in `.ivar/local.json` is ignored: `{}` sessions cannot capture requests",
                    provider.id()
                ),
            ));
        }
        return Ok(Decision {
            upstream: None,
            warnings,
        });
    }
    let upstream = (requested || setting.enabled).then_some(match provider {
        Provider::Codex => match setting.codex_upstream {
            CodexUpstream::Chatgpt => Upstream::CodexChatGpt,
            CodexUpstream::Api => Upstream::CodexApi,
        },
        _ => Upstream::Anthropic,
    });
    Ok(Decision { upstream, warnings })
}

fn unsupported(provider: Provider) -> Failure {
    Failure::blocked(
        "session.capture_unsupported",
        format!("`{}` sessions cannot capture requests", provider.id()),
    )
    .expected("`--capture` with the `claude-code` or `codex` provider")
    .actual(format!("provider `{}`", provider.id()))
    .fix(FixAction::safe(
        "session.capture_other_provider",
        "Drop `--capture`, or start the session with `--provider claude-code` or `--provider codex`.",
    ))
}

/// The `--capture` recorded in a session's `state.json`, read without
/// trusting it: a value that is not a boolean is `false`, with a warning.
pub(crate) fn recorded_request(view_dir: &Utf8Path) -> (bool, Option<Warning>) {
    let path = view_dir.join("state.json");
    let value = crate::infra::fs::read_text(&path)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|state| state.get("capture_requested").cloned());
    match value {
        None => (false, None),
        Some(serde_json::Value::Bool(requested)) => (requested, None),
        Some(_) => (
            false,
            Some(Warning::new(
                "session.capture_record_unreadable",
                path.as_str(),
                "`capture_requested` is not a boolean and is treated as false",
            )),
        ),
    }
}

/// `connect` launches nothing, so an agent that ran it is not behind the
/// proxy. Said once when the session it binds has capture on.
pub(crate) fn connect_warning(
    layout: &Layout,
    provider: Provider,
    session: &crate::domain::session::SessionRef,
) -> Option<Warning> {
    let (requested, _) = recorded_request(&session.view_dir);
    let on = resolve(layout, provider, requested)
        .ok()
        .is_some_and(|decision| decision.upstream.is_some());
    on.then(|| {
        Warning::new(
            "session.capture_not_launched",
            session.id.as_str(),
            "request capture is on for this session, but the agent that ran `connect` was not launched through the proxy, so its requests are not captured; launch the provider through `ivar session sandbox` to capture",
        )
    })
}

/// Refuse a launch whose provider already has a base URL or gateway: capture
/// never overrides one. `view_dir` is absent before the session exists.
///
/// # Errors
///
/// A blocked [`Failure`] naming where the base URL is set.
pub(crate) fn ensure_no_gateway(
    layout: &Layout,
    provider: Provider,
    view_dir: Option<&Utf8Path>,
    user_args: &[String],
) -> Result<(), Failure> {
    let mut dirs = vec![layout.root().to_path_buf()];
    dirs.extend(view_dir.map(Utf8Path::to_path_buf));
    let found = crate::providers::base_url_conflict(provider, &dirs, user_args);
    match found {
        None => Ok(()),
        Some(place) => Err(Failure::blocked(
            "session.capture_gateway_present",
            format!("request capture would override a base URL already set by {place}"),
        )
        .expected("no base URL or gateway configured for the provider")
        .actual(place)
        .fix(FixAction::safe(
            "session.capture_remove_gateway",
            "Remove that base URL for this session, or start the session without capture.",
        ))),
    }
}

/// A launch that captures: a reserved loopback port, the token, and the
/// directory the captures go to.
#[derive(Debug)]
pub(crate) struct Launch {
    bound: Bound,
    token: String,
    upstream: Upstream,
    dir: Utf8PathBuf,
}

impl Launch {
    /// Create the session's capture directory, reserve a port and draw a token.
    ///
    /// # Errors
    ///
    /// A failed [`Failure`] when the directory cannot be created or no
    /// loopback port can be bound: capture never silently turns off.
    pub(crate) fn prepare(
        layout: &Layout,
        session: &SessionId,
        upstream: Upstream,
    ) -> Result<Self, Failure> {
        crate::store::captures::create_session_dir(layout, session).map_err(|e| {
            Failure::failed(
                "session.capture_dir_failed",
                format!("could not create the capture directory: {e}"),
            )
        })?;
        let dir = layout.captures_dir().join(session.as_str());
        Ok(Self {
            bound: bind()?,
            token: new_token(),
            upstream,
            dir,
        })
    }

    /// Where the agent's requests are sent: carries the secret token.
    pub(crate) fn base_url(&self) -> String {
        format!("http://{}/{}", self.bound.local_addr(), self.token)
    }

    /// The directory captures are written to.
    pub(crate) fn dir(&self) -> &Utf8Path {
        &self.dir
    }

    /// Start serving. Call after the sandbox is applied, so the serving
    /// threads are confined like the agent.
    ///
    /// # Errors
    ///
    /// A failed [`Failure`] when the listener thread cannot start.
    pub(crate) fn serve(self, layout: &Layout, session: &SessionId) -> Result<Proxy, Failure> {
        crate::store::captures::serve_proxy(
            layout.clone(),
            session.clone(),
            self.bound,
            self.upstream,
            self.token,
        )
        .map_err(|e| {
            Failure::failed(
                "session.capture_proxy_failed",
                format!("could not start the capture proxy: {e}"),
            )
        })
    }
}

/// Reserve a loopback port, to prove capture can start.
///
/// # Errors
///
/// A failed [`Failure`] when no loopback port can be bound.
pub(crate) fn bind() -> Result<Bound, Failure> {
    Proxy::bind().map_err(|e| {
        Failure::failed(
            "session.capture_bind_failed",
            format!("could not bind a loopback port for the capture proxy: {e}"),
        )
        .fix(FixAction::safe(
            "session.capture_retry",
            "Free a loopback port and start the session again, or start it without capture.",
        ))
    })
}

/// At least 128 random bits as URL-safe text: two v4 UUIDs, no dashes.
pub(crate) fn new_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// Codex's argument pair for the base URL. It goes before the prompt, which
/// follows `--`.
pub(crate) fn codex_args(base_url: &str) -> [String; 2] {
    ["-c".to_owned(), format!("openai_base_url='{base_url}'")]
}

/// Point the agent at the proxy through its environment. Codex takes an
/// argument instead (see [`codex_args`]).
pub(crate) fn apply_env(command: Command, provider: Provider, base_url: &str) -> Command {
    match provider {
        // With a non-default base URL Claude Code turns tool search off and
        // inlines every tool schema, which would distort what is measured.
        Provider::ClaudeCode => command
            .env("ANTHROPIC_BASE_URL", base_url)
            .env("ENABLE_TOOL_SEARCH", "true"),
        _ => command,
    }
}

/// The one line a capturing session prints. It names the directory, never the URL.
pub(crate) fn notice(dir: &Utf8Path) -> String {
    format!("[ivar] request capture: model requests are being written to {dir}")
}

#[cfg(test)]
#[path = "../../../tests/unit/action/session/request_capture.rs"]
mod tests;
