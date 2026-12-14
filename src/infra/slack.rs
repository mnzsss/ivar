//! Slack's MCP server and the one client it accepts from a local tool.
//!
//! `mcp.slack.com` offers no dynamic client registration and no Client ID
//! Metadata Document. Anthropic's `productivity` plugin declares Slack's
//! partner app for Claude Code, a public PKCE client whose loopback callback
//! runs on port 3118.
//!
//! `infra` may import [`crate::error`] and nothing else from this crate.

/// Slack's MCP origin.
const ORIGIN: &str = "https://mcp.slack.com";

/// The public client ID for Slack's Claude Code partner app.
pub const PARTNER_CLIENT_ID: &str = "1601185624273.8899143856786";

/// The loopback port in the partner app's redirect URI.
pub const CALLBACK_PORT: u16 = 3118;

/// The redirect URI the partner app accepts on [`CALLBACK_PORT`].
pub const REDIRECT_URI: &str = "http://localhost:3118/callback";

/// Whether `url` has Slack's exact MCP origin.
#[must_use]
pub fn is_slack(url: &str) -> bool {
    url.strip_prefix(ORIGIN)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']))
}

#[cfg(test)]
#[path = "../../tests/unit/infra/slack.rs"]
mod tests;
