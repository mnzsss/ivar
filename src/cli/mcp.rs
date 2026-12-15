use clap::{Args, Subcommand};

use crate::action::mcp::add as mcp_add;
use crate::action::mcp::auth as mcp_auth;
use crate::action::mcp::edit as mcp_edit;
use crate::action::mcp::remove as mcp_remove;
use crate::action::mcp::status as mcp_status;

/// The `ivar mcp` surface: authenticating and inspecting the hall's declared MCP servers
/// under the session's provider.
#[derive(Debug, Subcommand)]
pub enum McpCommand {
    /// Declare an MCP server in `ivar.json` — HTTP (`--url`, or a known name:
    /// `figma`, `linear`,
    /// `slack`) or stdio (`--command`, its arguments after `--`) — and
    /// write it into every provider's MCP config. Adding a server already
    /// declared the same way changes nothing; the same name with a different
    /// definition is refused rather than overwritten. Prints the command to run
    /// next.
    Add(McpAddArgs),
    /// Replace a declared MCP server's definition — its HTTP URL or its stdio
    /// command — and rewrite every provider's MCP config. Changing the URL or
    /// the transport drops the server's OAuth registration and recorded `auth`
    /// and deletes the token ivar stored for it in the hall, so run
    /// `ivar mcp auth` again; an identical definition changes nothing and
    /// deletes nothing.
    Edit(McpEditArgs),
    /// Remove a declared MCP server from `ivar.json` and from every provider's
    /// MCP config, delete the token ivar stored for it in the hall, and delete
    /// its client secret from `.ivar/secrets/mcp.env` unless another server
    /// still uses it. Tokens a provider stored in its own credential store are
    /// left there.
    Remove(McpRemoveArgs),
    /// Authenticate one MCP server.
    ///
    /// A server declared with a URL takes one login, whatever providers the
    /// hall lists: ivar runs the OAuth flow itself, opens a browser once, keeps
    /// the token in `.ivar/secrets/mcp-tokens/`, records the client it used as
    /// the server's `oauth` block in `ivar.json` and writes every provider's
    /// MCP config again; each provider then reaches the server through ivar's
    /// proxy with that one token. A server that serves `initialize` with no
    /// challenge is logged in from the metadata at its well-known locations;
    /// with none there (no 200), one with no `oauth` block needs no
    /// authentication and one with a block fails (`flow.no_login_challenge`).
    /// A 429, a 5xx or a 200 that is not OAuth metadata is metadata ivar
    /// cannot read, never a sign that no login is needed. The client is the
    /// `oauth` block already in `ivar.json`, else Slack's partner client for
    /// Claude Code (a public client on loopback port 3118) for `mcp.slack.com`,
    /// else Figma's registrar, ivar's client metadata document or dynamic
    /// registration. A client secret is stored with the token. A stored token
    /// that is still valid or can be refreshed opens no browser unless
    /// `--force` is given. `--provider` and `--all-providers` change nothing
    /// for such a server, and the run says so; a login that fails under
    /// `--all-providers` is reported as failed for every provider.
    ///
    /// A server with no `oauth` block that ivar cannot start a login for (its
    /// metadata cannot be read, it refuses the client registration, or it
    /// offers no client) keeps a login per provider. Ivar reports why and
    /// runs the provider's own command
    /// (`claude mcp login <name>`, `opencode mcp auth <name>`,
    /// `codex mcp login <name>`) under the hall's default provider,
    /// `--provider`, or — with `--all-providers` — every provider the hall
    /// lists, one at a time, all attempted even after one fails. OMP has no
    /// login command, so there the run is refused with ivar's own failure
    /// (`flow.no_client_id` for a server that offers no client). The same
    /// happens under OpenCode for Figma. The run skips providers with a valid
    /// token unless `--force` is given. A local failure, a login that fails after
    /// the browser opens, or any failure for a server with an `oauth` block
    /// causes the run to fail.
    Auth(McpAuthArgs),
    /// Report credential status across declared MCP servers and available
    /// providers. For a server with an `oauth` block in `ivar.json`, which every
    /// provider reaches through `ivar mcp proxy`, each provider's row carries
    /// the state of the token ivar stores in the hall, with or without
    /// `--live`. For any other server it is the state in the provider's own
    /// credential store or, with `--live`, what the provider's CLI reports.
    Status(McpStatusArgs),
    /// Serve one hall MCP server over stdio. This is the entry each provider's
    /// config holds for every server of `ivar.json`. A stdio server's command
    /// runs from the hall root with this process's stdin and stdout. For an HTTP
    /// server, forwards each JSON-RPC message with the token stored in
    /// `.ivar/secrets/mcp-tokens/`, refreshing it when needed, and never opens a
    /// browser: a server that declares a login and has no usable token gets an
    /// error naming `ivar mcp auth`; one that declares none is sent no
    /// `Authorization` header. Messages a server sends inside a response stream
    /// are forwarded; messages it would send outside one, on the standalone event
    /// stream, are not.
    Proxy(McpProxyArgs),
}
/// Arguments for `ivar mcp add`.
#[derive(Debug, Args)]
pub struct McpAddArgs {
    /// The server's name in `ivar.json`'s `mcp` array. A known name (`figma`,
    /// `linear`, `slack`) fills in the URL.
    pub name: String,
    /// The server's HTTP URL. Required for names ivar does not know, unless
    /// `--command` declares a stdio server instead.
    #[arg(long, conflicts_with = "command")]
    pub url: Option<String>,
    /// Declare a stdio (`local`) server spawned with this executable.
    #[arg(long)]
    pub command: Option<String>,
    /// Arguments for `--command`, after `--`.
    #[arg(last = true, allow_hyphen_values = true, requires = "command")]
    pub args: Vec<String>,
}

impl From<McpAddArgs> for mcp_add::AddInput {
    fn from(args: McpAddArgs) -> Self {
        let McpAddArgs {
            name,
            url,
            command,
            args,
        } = args;
        Self {
            name,
            url,
            command,
            args,
        }
    }
}

/// Arguments for `ivar mcp edit`.
#[derive(Debug, Args)]
#[command(group(clap::ArgGroup::new("definition").required(true).args(["url", "command"])))]
pub struct McpEditArgs {
    /// The server's name, as declared in `ivar.json`'s `mcp` array.
    pub name: String,
    /// The server's new HTTP URL.
    #[arg(long)]
    pub url: Option<String>,
    /// Make it a stdio (`local`) server spawned with this executable.
    #[arg(long)]
    pub command: Option<String>,
    /// Arguments for `--command`, after `--`.
    #[arg(last = true, allow_hyphen_values = true, requires = "command")]
    pub args: Vec<String>,
}

impl From<McpEditArgs> for mcp_edit::EditInput {
    fn from(args: McpEditArgs) -> Self {
        let McpEditArgs {
            name,
            url,
            command,
            args,
        } = args;
        Self {
            name,
            url,
            command,
            args,
        }
    }
}

/// Arguments for `ivar mcp remove`.
#[derive(Debug, Args)]
pub struct McpRemoveArgs {
    /// The server's name, as declared in `ivar.json`'s `mcp` array.
    pub name: String,
}

impl From<McpRemoveArgs> for mcp_remove::RemoveInput {
    fn from(args: McpRemoveArgs) -> Self {
        let McpRemoveArgs { name } = args;
        Self { name }
    }
}

/// Arguments for `ivar mcp auth`.
#[derive(Debug, Args)]
pub struct McpAuthArgs {
    /// The server's name, as declared in `ivar.json`'s `mcp` array.
    pub server: String,
    /// The provider to log in under, for a server that keeps a login per
    /// provider. Defaults to the hall's default provider. Changes nothing for a
    /// server ivar logs in to itself. Conflicts with `--all-providers`.
    #[arg(long, conflicts_with = "all_providers")]
    pub provider: Option<String>,
    /// For a server that keeps a login per provider: log in under every
    /// provider the hall lists (`providers.available`), one at a time — each
    /// provider's login command takes over the terminal and waits on a
    /// browser. Every provider is attempted even if an earlier one fails.
    /// Changes nothing for a server ivar logs in to itself. Conflicts with
    /// `--provider`.
    #[arg(long)]
    pub all_providers: bool,
    /// Log in even when a valid token is already stored.
    #[arg(long)]
    pub force: bool,
}

impl From<McpAuthArgs> for mcp_auth::AuthInput {
    fn from(args: McpAuthArgs) -> Self {
        let McpAuthArgs {
            server,
            provider,
            all_providers,
            force,
        } = args;
        Self {
            server,
            provider,
            all_providers,
            force,
        }
    }
}

/// Arguments for `ivar mcp proxy`.
#[derive(Debug, Args)]
pub struct McpProxyArgs {
    /// A server in `ivar.json`'s `mcp` array that has a `url` and an `oauth` block.
    pub server: String,
}

/// Arguments for `ivar mcp status`.
#[derive(Debug, Args)]
pub struct McpStatusArgs {
    /// The server's name, as declared in `ivar.json`'s `mcp` array. When omitted, reports all servers.
    pub server: Option<String>,
    /// The provider to inspect. Defaults to checking all available providers in the hall.
    #[arg(long)]
    pub provider: Option<String>,
    /// Query live harness status via provider CLI rather than inspecting local credential stores only. Changes nothing for a server ivar proxies.
    #[arg(long)]
    pub live: bool,
}

impl From<McpStatusArgs> for mcp_status::StatusInput {
    fn from(args: McpStatusArgs) -> Self {
        let McpStatusArgs {
            server,
            provider,
            live,
        } = args;
        Self {
            server,
            provider,
            live,
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cli/mcp.rs"]
mod tests;
