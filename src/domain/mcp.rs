//! Types for hall-scoped MCP server definitions.
//!
//! The valhalla definition this ports: **MCP** — "Hall-scoped, per-provider
//! MCP server definitions that are part of the Canonical Hall Config.
//! Materialised at the hall root by `ivar sync` (`.mcp.json` for Claude Code,
//! the OpenCode equivalent) and discovered by walk-up from the View Dir, so
//! they apply to every session in the hall — the same shape as the hall skill
//! home. v1 stores only server-side definitions and references secrets via env
//! vars; it does not store secrets."
//!
//! # What lives here
//!
//! Two types: [`McpServerDef`], the per-server definition the manifest
//! carries, and [`McpOauth`], the pre-provisioned OAuth client a server whose
//! host cannot complete its own dynamic client registration needs (see
//! `crate::infra::figma` and `ivar mcp auth`). The *shape* of the on-disk
//! config is the harness layer's problem — `harness::config` translates this
//! into `.mcp.json` (Claude Code) or `opencode.json` (OpenCode) — because the
//! two harnesses spell the same definition differently (see below). `domain`
//! stays pure: no I/O, no provider knowledge beyond what
//! [`crate::domain::provider`] already owns.
//!
//! # The shape is Claude-Code-first
//!
//! `McpServerDef` models the Claude Code `.mcp.json` entry — `command` and
//! `args` as separate fields, `env` for the environment — because that is the
//! finer-grained shape and the OpenCode form is a lossless translation of it
//! (one `command` array, `environment` for the env map). The canonical shape
//! living here keeps the manifest format stable even though the two harnesses
//! render it differently.
//!
//! # No secrets
//!
//! `env` holds *references* — an env var name the harness resolves when it
//! spawns the server — never a secret value. `McpOauth.client_secret_env`
//! follows the exact same convention: it is the *name* of the environment
//! variable that holds the client secret at runtime, never the secret
//! itself. `client_id` is not a secret and is stored plainly. That is the
//! whole boundary: the definitions are committed to `ivar.json`, so they
//! cannot carry credentials.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use super::context::profile::Selection;
use super::name::HallName;

/// The canonical MCP transport: `http` or `local`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpTransport {
    Http,
    Local,
}

/// State of credentials for an MCP server × provider pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum CredentialState {
    NotApplicable,
    NotRequired,
    Authenticated,
    Expired,
    Missing,
    Unknown,
}

impl CredentialState {
    /// The canonical kebab-case identifier for this credential state,
    /// matching its serde serialization.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NotApplicable => "not-applicable",
            Self::NotRequired => "not-required",
            Self::Authenticated => "authenticated",
            Self::Expired => "expired",
            Self::Missing => "missing",
            Self::Unknown => "unknown",
        }
    }

    /// Whether this state indicates an issue requiring human or tool attention.
    #[must_use]
    pub fn needs_attention(self) -> bool {
        matches!(self, Self::Expired | Self::Missing | Self::Unknown)
    }
}

impl fmt::Display for CredentialState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.as_str())
    }
}

/// Whether an MCP server definition requires authentication.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthRequirement {
    NotApplicable,
    NotRequired,
    Required,
}

/// Validation errors for an MCP server definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpValidationError {
    InvalidTransport(String),
    MissingUrlForHttp,
    InvalidUrlForHttp(String),
    HttpWithUnsupportedFields,
    MissingCommandForLocal,
    EmptyCommandForLocal,
    LocalWithUrl,
    ArgsWithoutCommandForLocal,
    ArgsNotSupportedForHttp,
    BlankToolName,
}

impl fmt::Display for McpValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidTransport(t) => write!(
                f,
                "invalid transport type `{t}`; expected `http` or `local`"
            ),
            Self::MissingUrlForHttp => {
                write!(f, "using `http` transport is missing a `url`")
            }
            Self::InvalidUrlForHttp(url) => write!(
                f,
                "using `http` transport URL `{url}` is missing `http://` or `https://` prefix"
            ),
            Self::HttpWithUnsupportedFields => write!(
                f,
                "using `http` transport cannot have `command`, `args`, or `env` fields"
            ),
            Self::MissingCommandForLocal => {
                write!(f, "using `local` transport is missing a `command`")
            }
            Self::EmptyCommandForLocal => {
                write!(f, "using `local` transport has a blank `command`")
            }
            Self::LocalWithUrl => write!(f, "using `local` transport should not have a `url`"),
            Self::ArgsWithoutCommandForLocal => write!(
                f,
                "using `local` transport with `args` must also have a `command`"
            ),
            Self::ArgsNotSupportedForHttp => write!(f, "using `http` transport cannot have `args`"),
            Self::BlankToolName => write!(f, "`tools` lists a blank tool name"),
        }
    }
}

/// One MCP server definition: how a harness should spawn (or connect to) one
/// server, and nothing about the secrets it will need at runtime.
///
/// `type_` is the transport: `http` or `local`. A `local` server carries
/// `command` (plus `args`); an `http` one carries `url`. The harness
/// materialiser decides how the two spell the same facts on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpServerDef {
    /// The server's name — also the key its config hangs off in the
    /// harness's file. Unique within a hall's manifest.
    pub name: String,
    /// The transport: `http` or `local`.
    #[serde(rename = "type")]
    pub type_: String,
    /// The executable a `local` (stdio) server is spawned with.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    /// Arguments appended to [`Self::command`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    /// The URL a `http` (remote) server is reached at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Env vars the server is spawned with. Values are *references* — names
    /// the harness resolves at runtime — never stored secrets.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
    /// The OAuth client `ivar mcp auth`'s internal flow settled on: one it
    /// registered (Figma, dynamic registration) or ivar's Client ID Metadata
    /// Document. Absent when a provider-owned login handles the client.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub oauth: Option<McpOauth>,
    /// The authentication scheme the server is known to require, recorded once
    /// `ivar mcp auth` has left a credential behind. Separate from
    /// [`Self::oauth`]: this says the server *needs* OAuth, `oauth` names the
    /// client. A provider-owned login never gets an `oauth` block, yet still
    /// needs a token. Absent when nothing has shown the server needs auth.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth: Option<McpAuth>,
    /// Which of the server's tools a session may see: `{"allow": [...]}` or
    /// `{"deny": [...]}`. Absent means all of them. Context profiles narrow it
    /// further and never widen it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tools: Option<Selection>,
}

/// The authentication scheme an MCP server is recorded as requiring.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum McpAuth {
    /// The server requires OAuth.
    Oauth,
}

impl McpServerDef {
    /// Attempt to derive the canonical transport from the definition,
    /// rejecting invalid or obsolete spellings.
    ///
    /// # Errors
    ///
    /// Returns the raw transport string if it is neither `http` nor `local`.
    pub fn transport(&self) -> Result<McpTransport, String> {
        match self.type_.as_str() {
            "http" => Ok(McpTransport::Http),
            "local" => Ok(McpTransport::Local),
            other => Err(other.to_owned()),
        }
    }

    /// Validate the definition's invariants.
    ///
    /// # Errors
    ///
    /// Returns [`McpValidationError`] if the transport is unrecognised, an
    /// `http` server is missing a valid `http(s)://` URL or sets
    /// command/args meant for a local server, or a `local` server is missing
    /// its command or sets a URL meant for an `http` server.
    pub fn validate(&self) -> Result<(), McpValidationError> {
        let transport = self
            .transport()
            .map_err(McpValidationError::InvalidTransport)?;

        if let Some(tools) = &self.tools
            && tools.names().iter().any(|name| name.trim().is_empty())
        {
            return Err(McpValidationError::BlankToolName);
        }

        match transport {
            McpTransport::Http => {
                let url = self
                    .url
                    .as_ref()
                    .filter(|u| !u.trim().is_empty())
                    .ok_or(McpValidationError::MissingUrlForHttp)?;

                if !url.starts_with("http://") && !url.starts_with("https://") {
                    return Err(McpValidationError::InvalidUrlForHttp(url.to_owned()));
                }

                if self.args.is_some() {
                    return Err(McpValidationError::ArgsNotSupportedForHttp);
                }

                if self.command.is_some() || self.env.is_some() {
                    return Err(McpValidationError::HttpWithUnsupportedFields);
                }
            }
            McpTransport::Local => {
                if self.url.is_some() {
                    return Err(McpValidationError::LocalWithUrl);
                }

                if self.args.is_some() && self.command.is_none() {
                    return Err(McpValidationError::ArgsWithoutCommandForLocal);
                }

                let _command = self
                    .command
                    .as_ref()
                    .filter(|c| !c.trim().is_empty())
                    .ok_or(McpValidationError::MissingCommandForLocal)?;
            }
        }
        Ok(())
    }

    /// Build a definition from its required fields. The optional halves
    /// (`command`, `args`, `url`, `env`) start absent and are set with the
    /// chaining setters below.
    #[must_use]
    pub fn new(name: impl Into<String>, type_: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            type_: type_.into(),
            command: None,
            args: None,
            url: None,
            env: None,
            oauth: None,
            auth: None,
            tools: None,
        }
    }

    /// Set the executable a `local` (stdio) server is spawned with.
    #[must_use]
    pub fn command(mut self, command: impl Into<String>) -> Self {
        self.command = Some(command.into());
        self
    }

    /// Set the arguments appended to the command.
    #[must_use]
    pub fn args(mut self, args: Vec<String>) -> Self {
        self.args = Some(args);
        self
    }

    /// Set the URL a remote server is reached at.
    #[must_use]
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }

    /// Set the env vars the server is spawned with.
    #[must_use]
    pub fn env(mut self, env: BTreeMap<String, String>) -> Self {
        self.env = Some(env);
        self
    }

    /// Set the pre-provisioned OAuth client registration.
    #[must_use]
    pub fn oauth(mut self, oauth: McpOauth) -> Self {
        self.oauth = Some(oauth);
        self
    }

    /// Record the authentication scheme the server requires.
    #[must_use]
    pub fn auth(mut self, auth: McpAuth) -> Self {
        self.auth = Some(auth);
        self
    }

    /// The name a provider boundary keys this server by: `<hall>-<server>`.
    ///
    /// [`Self::name`] is the canonical, hall-portable identity the manifest
    /// validates and `ivar mcp auth` takes as its argument; this derived form
    /// exists only where a hall's servers must be disambiguated from every
    /// other hall's — a provider's config file, its login command, and the
    /// OAuth secret variable name. `name` is never overwritten with the
    /// result.
    #[must_use]
    pub fn materialised_name(&self, hall: &HallName) -> String {
        format!("{hall}-{}", self.name)
    }

    /// Whether `ivar.json` declares a login for this server: an `oauth` block
    /// or `auth: oauth`.
    #[must_use]
    pub fn declares_login(&self) -> bool {
        self.oauth.is_some() || self.auth == Some(McpAuth::Oauth)
    }

    /// Derive whether this server definition requires authentication.
    #[must_use]
    pub fn auth_requirement(&self) -> AuthRequirement {
        if self.type_ == "local" {
            AuthRequirement::NotApplicable
        } else if self.declares_login() {
            AuthRequirement::Required
        } else {
            AuthRequirement::NotRequired
        }
    }

    /// The stdio definition every provider gets for a server. The
    /// name stays, so the materialised `<hall>-<name>` does too.
    #[must_use]
    pub fn proxy_entry(&self) -> McpServerDef {
        McpServerDef::new(&self.name, "local")
            .command("ivar")
            .args(vec![
                "mcp".to_owned(),
                "proxy".to_owned(),
                self.name.clone(),
            ])
    }
}

/// The hall-qualified names of `servers`, sorted and deduplicated: the
/// list Claude Code approves through `enabledMcpjsonServers`, both in the
/// launch `--settings` flag and in the hall's `.claude/settings.json`.
#[must_use]
pub fn hall_mcp_allowlist(hall: &HallName, servers: &[McpServerDef]) -> Vec<String> {
    let mut names: Vec<String> = servers
        .iter()
        .map(|server| server.materialised_name(hall))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The OAuth client ivar authenticates a server with: a registration it
/// obtained, or ivar's Client ID Metadata Document URL as a public client.
///
/// `client_id` is not a secret and lives in the manifest directly.
/// `client_secret_env` is the *name* of the environment variable that holds
/// the client secret at runtime — never the secret's value — the same
/// reference convention [`McpServerDef::env`] already follows. `redirect_uri`
/// is deliberately not a field here: it is derived by the harness layer from
/// the host's requirement and the harness's own default callback port, not
/// stored per-server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct McpOauth {
    /// The `client_id`: issued by a registration, or the metadata document URL. Not a secret.
    pub client_id: String,
    /// The name of the environment variable that holds the client secret at
    /// runtime. Absent for a public client, which has no secret: a
    /// registration answering `token_endpoint_auth_method: "none"` issues
    /// none, and PKCE alone authenticates the exchange.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret_env: Option<String>,
    /// The server's discovered OAuth token endpoint URL, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_url: Option<String>,
    /// The server's discovered OAuth resource identifier, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
}

impl McpOauth {
    /// A confidential client whose secret is named by `client_secret_env`: the
    /// shape an older hall's `ivar.json` carries, which ivar no longer writes.
    #[cfg(test)]
    #[must_use]
    pub fn new(client_id: impl Into<String>, client_secret_env: impl Into<String>) -> Self {
        Self {
            client_id: client_id.into(),
            client_secret_env: Some(client_secret_env.into()),
            token_url: None,
            resource: None,
        }
    }

    /// A public client: registered, but issued no secret.
    #[must_use]
    pub fn public(client_id: impl Into<String>) -> Self {
        Self {
            client_id: client_id.into(),
            client_secret_env: None,
            token_url: None,
            resource: None,
        }
    }

    /// Set the OAuth token endpoint URL.
    #[must_use]
    pub fn token_url(mut self, url: impl Into<String>) -> Self {
        self.token_url = Some(url.into());
        self
    }

    /// Set the OAuth resource identifier.
    #[must_use]
    pub fn resource(mut self, resource: impl Into<String>) -> Self {
        self.resource = Some(resource.into());
        self
    }
}

/// A curated, known remote MCP server that can be added by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpPreset {
    /// The server's canonical preset name (e.g. `figma`, `linear`, `slack`).
    pub name: &'static str,
    /// The canonical remote HTTP endpoint URL.
    pub url: &'static str,
}

/// Curated remote MCP server presets.
pub const MCP_PRESETS: &[McpPreset] = &[
    McpPreset {
        name: "figma",
        url: "https://mcp.figma.com/mcp",
    },
    McpPreset {
        name: "linear",
        url: "https://mcp.linear.app/mcp",
    },
    McpPreset {
        name: "slack",
        url: "https://mcp.slack.com/mcp",
    },
];

/// Look up an MCP server preset by name.
#[must_use]
pub fn mcp_preset(name: &str) -> Option<&'static McpPreset> {
    MCP_PRESETS.iter().find(|preset| preset.name == name)
}

#[cfg(test)]
#[path = "../../tests/unit/domain/mcp.rs"]
mod tests;
