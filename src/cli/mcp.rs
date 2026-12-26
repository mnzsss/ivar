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
    /// and deletes the token ivar stored for it in the hall and this machine's
    /// OAuth client for it, so run `ivar mcp auth` again; an identical
    /// definition changes nothing and deletes nothing.
    Edit(McpEditArgs),
    /// Remove a declared MCP server from `ivar.json` and from every provider's
    /// MCP config, delete the token ivar stored for it in the hall and this
    /// machine's OAuth client for it, and delete its client secret from
    /// `.ivar/secrets/mcp.env` unless another server still uses it. Tokens a
    /// provider stored in its own credential store are left there.
    Remove(McpRemoveArgs),
    /// Authenticate one MCP server, once per hall and machine.
    ///
    /// Every provider reaches every server through `ivar mcp proxy`, so no
    /// provider logs in by itself and `--provider` and `--all-providers`
    /// change nothing (the run says so). A stdio server needs no login. A
    /// server declared with a URL takes one login: ivar runs the OAuth flow
    /// itself, opens a browser once, keeps the token in
    /// `.ivar/secrets/mcp-tokens/` and writes every provider's MCP config
    /// again. A server that serves `initialize` with no challenge is logged in
    /// from the metadata at its well-known locations; with none there (no 200),
    /// a server with neither an `oauth` block nor `auth: oauth` needs no
    /// authentication and one with either fails (`flow.no_login_challenge`). A
    /// 429, a 5xx or a 200 that is not OAuth metadata is metadata ivar cannot
    /// read, never a sign that no login is needed.
    ///
    /// The client is this machine's, in `.ivar/secrets/mcp-clients/<server>.json`
    /// when it was registered for the server's current URL, else the `oauth` block in `ivar.json`, else Slack's partner client (a
    /// public client on loopback port 3118) for `mcp.slack.com`, else Figma's
    /// registrar, ivar's client metadata document or dynamic registration. A
    /// client issued with a secret is per machine: it stays in `mcp-clients/`
    /// and `ivar.json` records only `auth: oauth`; a public client is recorded
    /// as the server's `oauth` block. An `oauth` block whose secret is on this
    /// machine moves to `mcp-clients/` (and leaves `ivar.json`); one whose
    /// secret is not here makes ivar register a client for this machine. A
    /// server that refuses a client issued with a secret (`invalid_client`)
    /// gets a new registration and one retry. A server ivar finds no client for fails
    /// with `mcp.no_client`. A stored token that is still valid or can be
    /// refreshed opens no browser unless `--force` is given; a login that
    /// fails under `--all-providers` is reported as failed for every provider.
    ///
    /// A server with no OAuth login that takes `Authorization: Bearer <key>`
    /// gets its key with `--token-stdin`.
    Auth(McpAuthArgs),
    /// Report credential status across declared MCP servers and available
    /// providers. Every provider reaches every server through `ivar mcp proxy`,
    /// so each provider's row carries the state of the token ivar stores in the
    /// hall; a server that declares no login reads `not-required` unless a key
    /// or a token is stored for it, and a stdio server `not-applicable`.
    Status(McpStatusArgs),
    /// Serve one hall MCP server over stdio. This is the entry each provider's
    /// config holds for every server of `ivar.json`. A stdio server's command
    /// runs from the hall root with this process's stdin and stdout. For an HTTP
    /// server, forwards each JSON-RPC message with the token stored in
    /// `.ivar/secrets/mcp-tokens/`, refreshing it when needed, and never opens a
    /// browser: a server that declares a login and has no usable token gets an
    /// error naming `ivar mcp auth`; one that declares none is sent no
    /// `Authorization` header unless a key or a token is stored for it.
    /// Messages a server sends inside a response stream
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
    /// Kept for compatibility; changes nothing: ivar keeps one login per server
    /// for every provider. Conflicts with `--all-providers`.
    #[arg(long, conflicts_with = "all_providers")]
    pub provider: Option<String>,
    /// Kept for compatibility; changes nothing but how a failed login is
    /// reported: as a failed run for every provider the hall lists instead of
    /// a refusal. Conflicts with `--provider`.
    #[arg(long)]
    pub all_providers: bool,
    /// Log in even when a valid token is already stored.
    #[arg(long)]
    pub force: bool,
    /// A display alias for the account used in this login: 1-32 characters of
    /// `[A-Za-z0-9_-]`. Needs an HTTP server, and `--force` or `--token-stdin`.
    #[arg(long)]
    pub account_label: Option<String>,
    /// Read a fixed key from stdin (a pipe or a file, never a terminal), check
    /// it with one request to the server and store it with the hall's tokens,
    /// replacing any login or key, with no `--force`. A 401 or 403 stores
    /// nothing; any other answer but a 2xx, or none, stores it with a warning.
    /// HTTP servers only. Takes `--account-label` without `--force`.
    #[arg(long, conflicts_with_all = ["provider", "all_providers"])]
    pub token_stdin: bool,
}

impl From<McpAuthArgs> for mcp_auth::AuthInput {
    fn from(args: McpAuthArgs) -> Self {
        let McpAuthArgs {
            server,
            provider,
            all_providers,
            force,
            account_label,
            token_stdin,
        } = args;
        Self {
            server,
            provider,
            all_providers,
            force,
            account_label,
            token_stdin,
        }
    }
}

/// Arguments for `ivar mcp proxy`.
#[derive(Debug, Args)]
pub struct McpProxyArgs {
    /// A server in `ivar.json`'s `mcp` array, HTTP or stdio.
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
    /// Kept for compatibility; changes nothing. No provider holds a token of its own for a hall server, so there is no provider CLI to ask.
    #[arg(long)]
    pub live: bool,
    /// Explain each row: where the server is declared, the profile and account that apply, the transport, and the last outcome seen for the server (a success is never inferred from a saved credential). Reads local files only; makes no call.
    #[arg(long)]
    pub explain: bool,
}

impl From<McpStatusArgs> for mcp_status::StatusInput {
    fn from(args: McpStatusArgs) -> Self {
        let McpStatusArgs {
            server,
            provider,
            live,
            explain,
        } = args;
        Self {
            server,
            provider,
            live,
            explain,
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/cli/mcp.rs"]
mod tests;
