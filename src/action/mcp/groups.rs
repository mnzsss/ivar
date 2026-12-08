//! Named groups of the tools `ivar graph mcp` serves.
//!
//! A profile enables ivar's own tools by group name (`ivar_tools`) instead of by tool
//! name, so a new tool joins the surface of every profile that already names its group.
//! Every tool belongs to exactly one group; the tests keep that true.

use std::fmt;
use std::str::FromStr;

/// One named group of ivar MCP tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ToolGroup {
    /// The code graph tools: `graph_explore`, `get_*`, `refresh_index`, `graph_feedback`.
    Graph,
    /// Memory tools that only read: queries, page reads, observations, status, lint.
    MemoryRead,
    /// Memory tools that change a page or record a review.
    MemoryWrite,
    /// Handoffs and messages between sessions.
    Handoff,
    /// The static context inventory (`context_inspect`).
    Context,
}

impl ToolGroup {
    /// Every group, in the order docs and errors list them.
    pub const ALL: [Self; 5] = [
        Self::Graph,
        Self::MemoryRead,
        Self::MemoryWrite,
        Self::Handoff,
        Self::Context,
    ];

    /// The name a profile and `--groups` use.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Graph => "graph",
            Self::MemoryRead => "memory.read",
            Self::MemoryWrite => "memory.write",
            Self::Handoff => "handoff",
            Self::Context => "context",
        }
    }

    /// The group `tool` belongs to, or `None` for a tool ivar does not serve.
    #[must_use]
    pub fn of(tool: &str) -> Option<Self> {
        Some(match tool {
            "graph_explore" | "get_callers" | "get_callees" | "get_file_outline"
            | "get_affected_tests" | "get_path" | "get_impact" | "refresh_index"
            | "get_dead_code" | "get_complexity" | "get_hierarchy" | "graph_feedback" => {
                Self::Graph
            }
            "memory_query"
            | "memory_status"
            | "memory_read_page"
            | "memory_recent"
            | "memory_read_session_observations"
            | "memory_lint" => Self::MemoryRead,
            "memory_write_page" | "memory_patch_page" | "memory_delete_page" | "memory_review" => {
                Self::MemoryWrite
            }
            _ if tool.starts_with("memory_handoff_") || tool.starts_with("memory_message_") => {
                Self::Handoff
            }
            "context_inspect" => Self::Context,
            _ => return None,
        })
    }
}

impl fmt::Display for ToolGroup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

impl FromStr for ToolGroup {
    type Err = String;

    fn from_str(name: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|group| group.name() == name)
            .ok_or_else(|| {
                let known: Vec<&str> = Self::ALL.into_iter().map(Self::name).collect();
                format!(
                    "unknown tool group `{name}`; known groups: {}",
                    known.join(", ")
                )
            })
    }
}

/// Parses a comma-separated group list such as `graph,memory.read`.
///
/// # Errors
///
/// The message naming the first unknown group.
pub fn parse_groups(list: &str) -> Result<Vec<ToolGroup>, String> {
    list.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::parse)
        .collect()
}

#[cfg(test)]
#[path = "../../../tests/unit/action/mcp/groups.rs"]
mod tests;
