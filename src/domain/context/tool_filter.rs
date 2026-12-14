//! The tool filter one MCP server ends up with in a session.
//!
//! The server's own `tools` in `ivar.json` is the widest the session can see,
//! and the resolved profile's selection for that server narrows it. A layer
//! never widens: a name the base excludes stays excluded whatever the profile
//! says. This is only the arithmetic and the native spelling; where each
//! harness reads the result is `harness::config`'s business.
//!
//! A filter is **visibility, not permission**. A tool a session does not see
//! can still be run by a harness that is told to, and the guard is what
//! decides whether it may run.

use std::collections::BTreeSet;

use crate::domain::mcp::McpServerDef;
use crate::domain::name::HallName;

use super::profile::{Resolved, Selection};

/// One server's effective filter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerFilter {
    /// The server's name as the harness knows it (`<hall>-<name>`).
    pub server: String,
    pub selection: Selection,
}

/// `over` applied on top of `base`: never wider than `base`.
#[must_use]
pub fn narrow(base: &Selection, over: &Selection) -> Selection {
    let set = |names: &[String]| names.iter().cloned().collect::<BTreeSet<_>>();
    match (base, over) {
        (Selection::Deny(a), Selection::Deny(b)) => {
            Selection::Deny(set(a).union(&set(b)).cloned().collect())
        }
        (Selection::Allow(a), Selection::Allow(b)) => {
            Selection::Allow(set(a).intersection(&set(b)).cloned().collect())
        }
        (Selection::Allow(a), Selection::Deny(b)) => {
            Selection::Allow(set(a).difference(&set(b)).cloned().collect())
        }
        (Selection::Deny(a), Selection::Allow(b)) => {
            Selection::Allow(set(b).difference(&set(a)).cloned().collect())
        }
    }
}

/// The filter each hall server has in a session under `profile`. A server
/// with nothing to exclude has none.
#[must_use]
pub fn effective(
    servers: &[McpServerDef],
    profile: &Resolved,
    hall: &HallName,
) -> Vec<ServerFilter> {
    servers
        .iter()
        .filter_map(|server| {
            let over = profile.mcp.get(&server.name).map(|t| &t.value);
            let selection = match (server.tools.as_ref(), over) {
                (Some(base), Some(over)) => narrow(base, over),
                (Some(only), None) | (None, Some(only)) => only.clone(),
                (None, None) => return None,
            };
            if matches!(&selection, Selection::Deny(names) if names.is_empty()) {
                return None;
            }
            Some(ServerFilter {
                server: server.materialised_name(hall),
                selection,
            })
        })
        .collect()
}

pub(crate) fn claude_name(server: &str) -> String {
    server
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// The Claude Code spelling of one tool: `mcp__<server>__<tool>`, with the
/// characters Claude Code does not allow in a server name replaced by `_`.
#[must_use]
pub fn claude_rule(server: &str, tool: &str) -> String {
    format!("mcp__{}__{tool}", claude_name(server))
}

/// The prefix of every Claude Code rule ivar writes for `hall`.
///
/// Ownership is by prefix, and `claude_name` is lossy: a hall whose name has
/// characters outside `[A-Za-z0-9_-]` (`a.b`) shares a prefix with its
/// sanitised twin (`a_b`), so a user's own `mcp__a_b-…` rule would be claimed.
/// Hall names with only those characters are unambiguous.
#[must_use]
pub fn claude_owned_prefix(hall: &HallName) -> String {
    format!("mcp__{}-", claude_name(hall.as_str()))
}

/// What Claude Code can do with `filters`: the `disallowedTools` entries for
/// the deny lists, and the servers whose allow list it cannot express.
///
/// Claude Code has no allow-only mechanism that excludes tools added later,
/// and a deny list built from a catalog snapshot would leave them available
/// ([ADR 0016, D1](../../../docs/adr/0016-context-selection-through-native-harness-mechanisms.md)).
/// Those servers are reported, never filtered.
#[must_use]
pub fn claude_rules(filters: &[ServerFilter]) -> (Vec<String>, Vec<String>) {
    let mut rules = BTreeSet::new();
    let mut unsupported = Vec::new();
    for filter in filters {
        match &filter.selection {
            Selection::Deny(names) => {
                rules.extend(names.iter().map(|tool| claude_rule(&filter.server, tool)));
            }
            Selection::Allow(_) => unsupported.push(filter.server.clone()),
        }
    }
    (rules.into_iter().collect(), unsupported)
}

/// How many tools a suggestion names at most.
const SUGGESTED_TOOLS: usize = 3;

/// A filter the user may accept for one server. ivar never applies it: it
/// names the tools whose schemas weigh most, so the user can decide whether
/// the session needs them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Suggestion {
    pub server: String,
    /// The largest tools by schema bytes, biggest first.
    pub tools: Vec<SuggestedTool>,
    /// What the named tools add up to.
    pub bytes: u64,
    /// What every tool of the server adds up to.
    pub server_bytes: u64,
    pub tool_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SuggestedTool {
    pub name: String,
    pub schema_bytes: u64,
}

/// The tools of `server` worth a look, from the schema bytes `ivar context
/// inspect --live-mcp` measured per tool. `None` when the server has no more
/// tools than a suggestion would name, or when nothing weighs anything.
#[must_use]
pub fn suggest(server: &str, tools: &[(String, u64)]) -> Option<Suggestion> {
    if tools.len() <= SUGGESTED_TOOLS {
        return None;
    }
    let mut sorted: Vec<&(String, u64)> = tools.iter().collect();
    sorted.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let top: Vec<SuggestedTool> = sorted
        .into_iter()
        .take(SUGGESTED_TOOLS)
        .map(|(name, bytes)| SuggestedTool {
            name: name.clone(),
            schema_bytes: *bytes,
        })
        .collect();
    let bytes = top.iter().map(|t| t.schema_bytes).sum();
    (bytes > 0).then(|| Suggestion {
        server: server.to_owned(),
        tools: top,
        bytes,
        server_bytes: tools.iter().map(|(_, b)| b).sum(),
        tool_count: tools.len() as u64,
    })
}

impl Suggestion {
    /// The one-line text a human sees. It says what could be hidden and how to
    /// accept, and that hiding is not a permission.
    #[must_use]
    pub fn describe(&self) -> String {
        let names: Vec<String> = self
            .tools
            .iter()
            .map(|t| format!("{} ({} bytes)", t.name, t.schema_bytes))
            .collect();
        format!(
            "{}: {} of {} tools weigh {} of {} schema bytes: {}. Nothing is hidden; to accept, add them to `tools.deny` of this server in `ivar.json`. Hiding a tool is not a permission: the guard still decides what runs.",
            self.server,
            self.tools.len(),
            self.tool_count,
            self.bytes,
            self.server_bytes,
            names.join(", "),
        )
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/context/tool_filter.rs"]
mod tests;
