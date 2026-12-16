//! Paths under `<hall>/.ivar/secrets/`, the hall's local, gitignored secrets.

use super::*;

impl Layout {
    /// `<hall>/.ivar/secrets/` — where a setup script reads values git does not
    /// carry, and where Ivar stores managed MCP credentials in `mcp.env`.
    /// Gitignored by the same `.ivar/*` rule that covers the rest of local state.
    ///
    /// General per-repo secrets in this directory are hand-maintained and never
    /// written by `ivar`. This location is handed to setup scripts through
    /// `IVAR_SECRETS_DIR`. Ivar itself writes [`Self::mcp_secrets_env`],
    /// [`Self::mcp_tokens_dir`], [`Self::mcp_clients_dir`] and
    /// [`Self::agent_secrets_env`].
    #[must_use]
    pub fn secrets_dir(&self) -> Utf8PathBuf {
        self.ivar_dir().join("secrets")
    }

    /// `<hall>/.ivar/secrets/mcp.env` — local, gitignored storage for
    /// Ivar-managed MCP OAuth client credentials.
    ///
    /// Managed directly by `store::mcp_secrets`, owner-only on Unix.
    #[must_use]
    pub fn mcp_secrets_env(&self) -> Utf8PathBuf {
        self.secrets_dir().join("mcp.env")
    }

    /// `<hall>/.ivar/secrets/mcp-tokens/` — one token file per MCP server ivar logged in to.
    #[must_use]
    pub fn mcp_tokens_dir(&self) -> Utf8PathBuf {
        self.secrets_dir().join("mcp-tokens")
    }

    /// `<hall>/.ivar/secrets/mcp-clients/` — the OAuth client this machine
    /// uses for each MCP server, one file per server.
    #[must_use]
    pub fn mcp_clients_dir(&self) -> Utf8PathBuf {
        self.secrets_dir().join("mcp-clients")
    }

    /// `<hall>/.ivar/secrets/agents.env` — values for agents' `secrets`.
    #[must_use]
    pub fn agent_secrets_env(&self) -> Utf8PathBuf {
        self.secrets_dir().join("agents.env")
    }
}
