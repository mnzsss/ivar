//! `ivar mcp status --explain`: where a server's configuration comes from, the
//! profile that applies, the account, and the last outcome seen for it.
//!
//! Everything here is read from disk; nothing calls the network. The health
//! signal belongs to the server, shared by every provider: it never claims a
//! given session made the call. A saved credential is reported separately in
//! the row's `state` and is never taken for a success.

use serde::Serialize;

use crate::action::Ctx;
use crate::action::context::profile::resolved_for_view;
use crate::action::session::env::SessionEnv;
use crate::domain::mcp::McpServerDef;
use crate::domain::provider::Provider;
use crate::domain::session::SessionState;
use crate::infra::clock;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::{mcp_health, mcp_tokens};

/// Why a row explains more than the credential.
#[derive(Debug, Clone, Serialize)]
pub struct Diagnostic {
    pub origin: Origin,
    pub profile: ProfileChoice,
    pub account: Account,
    pub transport: String,
    /// What the last-result signal is about: the server, whichever provider
    /// or session reached it.
    pub observation_scope: ObservationScope,
    pub last_result: LastResult,
    pub last_success: LastSuccess,
}

#[derive(Debug, Clone, Serialize)]
pub struct Origin {
    pub kind: OriginKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OriginKind {
    /// Declared in the `mcp` field of the hall's `ivar.json`.
    HallManifest,
}

impl OriginKind {
    /// Where to look, as `file:field`.
    pub fn location(self) -> &'static str {
        match self {
            Self::HallManifest => "ivar.json:mcp",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationScope {
    /// The server, whichever provider or session reached it.
    Server,
}

impl ObservationScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Server => "server",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProfileChooser {
    Session,
    Implicit,
    Unknown,
}

impl ProfileChooser {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Implicit => "implicit",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProfileChoice {
    /// `None` when no session proves a profile for this row.
    pub name: Option<String>,
    pub chosen_by: ProfileChooser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountSource {
    UserLabel,
    /// A login exists or may exist, but no label was given.
    None,
    /// The server declares no login and no token is stored for it.
    NotApplicable,
}

impl AccountSource {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UserLabel => "user_label",
            Self::None => "none",
            Self::NotApplicable => "not_applicable",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Account {
    pub label: Option<String>,
    pub source: AccountSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultStatus {
    Success,
    Failure,
    Unknown,
    Disabled,
}

#[derive(Debug, Clone, Serialize)]
pub struct LastResult {
    pub status: ResultStatus,
    /// Unix seconds of the observation, when there was one.
    pub at: Option<u64>,
    /// Why the status is `unknown` or `disabled`.
    pub reason: Option<&'static str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LastSuccess {
    /// Unix seconds; `None` when no success is known.
    pub at: Option<u64>,
}

/// The session the run belongs to, when it is one of this hall's.
fn current_session(ctx: &Ctx, layout: &Layout) -> Option<(Provider, Option<String>)> {
    let ambient = std::env::var("IVAR_SESSION_ID").ok();
    let env = SessionEnv::resolve_for_agent(&ctx.cwd, ambient.as_deref())
        .ok()
        .flatten()
        .filter(|env| env.hall.as_path() == layout.root())?;
    let state = SessionState::read(&env.view_dir).ok().flatten()?;
    Some((env.provider, state.profile().map(str::to_owned)))
}

/// What the explanation needs once per run, not per row.
pub(crate) struct Explainer<'a> {
    layout: &'a Layout,
    manifest: &'a Manifest,
    session: Option<(Provider, Option<String>)>,
    now: u64,
}

impl<'a> Explainer<'a> {
    pub(crate) fn new(ctx: &Ctx, layout: &'a Layout, manifest: &'a Manifest) -> Self {
        Self {
            layout,
            manifest,
            session: current_session(ctx, layout),
            now: u64::try_from(clock::now_epoch_secs()).unwrap_or_default(),
        }
    }

    pub(crate) fn explain(&self, server: &McpServerDef, provider: Provider) -> Diagnostic {
        Diagnostic {
            origin: Origin {
                kind: OriginKind::HallManifest,
            },
            profile: self.profile(provider),
            account: self.account(server),
            transport: server.type_.clone(),
            observation_scope: ObservationScope::Server,
            last_result: self.last_result(server),
            last_success: LastSuccess {
                at: self
                    .manifest
                    .context_telemetry()
                    .then(|| self.health(server))
                    .flatten()
                    .and_then(|h| h.last_success_at),
            },
        }
    }

    /// The profile of the running session, only for the provider that session
    /// runs under; any other row has no proof of one.
    fn profile(&self, provider: Provider) -> ProfileChoice {
        let unknown = ProfileChoice {
            name: None,
            chosen_by: ProfileChooser::Unknown,
        };
        let Some((session_provider, profile)) = &self.session else {
            return unknown;
        };
        if *session_provider != provider {
            return unknown;
        }
        match resolved_for_view(self.layout, self.manifest, profile.as_deref()) {
            Ok(resolved) => ProfileChoice {
                name: Some(resolved.name.clone()),
                chosen_by: match resolved.chosen_by {
                    crate::domain::context::profile::Choice::Implicit => ProfileChooser::Implicit,
                    // The session holds the name; how it came to hold it is
                    // not recorded, so the session is what is named.
                    _ => ProfileChooser::Session,
                },
            },
            Err(_) => unknown,
        }
    }

    fn account(&self, server: &McpServerDef) -> Account {
        let url = server.url.as_deref().unwrap_or_default();
        let token = mcp_tokens::read(self.layout, &server.name)
            .ok()
            .flatten()
            .filter(|token| token.server_url == url);
        // No declared login, but a key may be stored for it.
        if token.is_none() && !server.declares_login() {
            return Account {
                label: None,
                source: AccountSource::NotApplicable,
            };
        }
        let label = token.and_then(|token| token.account_label);
        let source = if label.is_some() {
            AccountSource::UserLabel
        } else {
            AccountSource::None
        };
        Account { label, source }
    }

    /// The stored summary, when it holds for this definition and login.
    fn health(&self, server: &McpServerDef) -> Option<mcp_health::McpHealth> {
        let url = server.url.as_deref()?;
        let generation = mcp_tokens::login_generation(self.layout, &server.name, url)?;
        if server.declares_login() && generation.is_none() {
            return None;
        }
        mcp_health::read_stored(
            self.layout,
            &server.name,
            &mcp_health::definition_digest(server),
            generation.as_deref(),
            self.now,
        )
    }

    fn last_result(&self, server: &McpServerDef) -> LastResult {
        let unknown = |reason| LastResult {
            status: ResultStatus::Unknown,
            at: None,
            reason: Some(reason),
        };
        if server.url.is_none() {
            return unknown("stdio_passthrough");
        }
        if !self.manifest.context_telemetry() {
            return LastResult {
                status: ResultStatus::Disabled,
                at: None,
                reason: Some("telemetry_off"),
            };
        }
        match self.health(server) {
            Some(health) => LastResult {
                status: match health.last_outcome {
                    mcp_health::HealthOutcome::Success => ResultStatus::Success,
                    mcp_health::HealthOutcome::Failure => ResultStatus::Failure,
                },
                at: Some(health.last_result_at),
                reason: None,
            },
            None => unknown("no_observed_call"),
        }
    }
}
