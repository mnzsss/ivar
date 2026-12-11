//! The native agent one context profile becomes.
//!
//! Every profile of the hall except the implicit `all` is offered to the
//! harness as the agent `ivar-<profile>`, so a subagent can run with a
//! narrower context than its session
//! ([ADR 0016, D7](../../../docs/adr/0016-context-selection-through-native-harness-mechanisms.md#d7--native-agents)).
//! An agent's effective context is the intersection of its profile and the
//! session's ([`Resolved::intersect`]): it only narrows, never widens. `policy`
//! is always carried.
//!
//! Pure: this is the arithmetic. Spelling it in each harness's format and
//! writing the files is `harness::config`'s and the action's business. What a
//! format cannot express is never faked: [`Gap`] names it.
//!
//! A hidden tool or skill is visibility, not permission: the guard still
//! decides what the agent may run.

use crate::domain::mcp::McpServerDef;
use crate::domain::name::HallName;

use super::profile::{Resolved, Selection};
use super::root_file;
use super::tool_filter::{self, ServerFilter};

/// What every agent ivar writes is named by.
pub const PREFIX: &str = "ivar-";

/// The agent a profile becomes.
#[must_use]
pub fn name(profile: &str) -> String {
    format!("{PREFIX}{profile}")
}

/// What one agent carries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    /// `ivar-<profile>`.
    pub name: String,
    pub profile: String,
    /// One line naming the profile.
    pub description: String,
    /// The `ivar:policy` blocks of `HALL.md`. Empty when `HALL.md` has none:
    /// it is then all policy and the hall root delivers it whole.
    pub policy: String,
    /// The skills the agent sees, `None` for all.
    pub skills: Option<Selection>,
    /// The tool filter of each hall MCP server under the intersection.
    pub filters: Vec<ServerFilter>,
    /// What the profile restricts that a native agent cannot express.
    pub unexpressed: Vec<String>,
}

/// The agent for `profile` inside a session running `session`.
#[must_use]
pub fn build(
    profile: &Resolved,
    session: &Resolved,
    servers: &[McpServerDef],
    hall: &HallName,
    hall_instructions: &str,
) -> Agent {
    let effective = Resolved::intersect(profile, session);
    let mut unexpressed = Vec::new();
    if effective.sources.is_some() || !effective.on_demand.is_empty() {
        unexpressed.push(
            "instruction sources and deferrals: a native agent inherits the session's instructions"
                .to_owned(),
        );
    }
    if effective.ivar_tools.is_some() {
        unexpressed.push("ivar's own MCP tool groups".to_owned());
    }
    Agent {
        name: name(&profile.name),
        profile: profile.name.clone(),
        description: format!(
            "ivar context profile `{}`: a narrower context than the session. Hidden is not blocked, the guard still decides.",
            profile.name
        ),
        policy: root_file::policy_blocks(hall_instructions).unwrap_or_default(),
        skills: effective.skills.clone().map(|t| t.value),
        filters: tool_filter::effective(servers, &effective, hall),
        unexpressed,
    }
}

/// Something about an agent one provider's format cannot express.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    pub agent: String,
    pub reason: String,
}

#[cfg(test)]
#[path = "../../../tests/unit/domain/context/agent.rs"]
mod tests;
