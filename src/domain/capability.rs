//! What each provider supports among the features that depend on one.
//! Not the launch flags of `crate::providers::Capabilities`: these are
//! hall-memory features (capture, brief, …) that a provider either
//! carries or explains why it does not.

use serde::Serialize;

use crate::domain::context::usage::Harness;
use crate::domain::provider::Provider;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    Supported,
    NotSupported(&'static str),
}

/// The evidence available for a context capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ContextState {
    Verified,
    Partial,
    Unknown,
    Unsupported,
}

impl ContextState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Partial => "partial",
            Self::Unknown => "unknown",
            Self::Unsupported => "unsupported",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ContextCapability {
    pub state: ContextState,
    pub detail: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ContextSupport {
    pub static_inventory: ContextCapability,
    pub telemetry_import: ContextCapability,
    pub verified_telemetry_version: Option<&'static str>,
    /// The bytes of instructions the harness loads before it truncates them,
    /// when it declares a limit (Codex `project_doc_max_bytes`).
    pub instruction_limit_bytes: Option<u64>,
    pub gateway_importer: ContextCapability,
    /// Whether a profile removes excluded hall skills from what the harness
    /// discovers. ivar owns the session's view dir, never the user's or a
    /// plugin's skills.
    pub skill_filters: ContextCapability,
    pub mcp_tool_filters: ContextCapability,
    pub native_agents: ContextCapability,
    pub deferred_schemas: ContextCapability,
    /// Opt-in local capture of the model requests a session sends
    /// (`ivar session start --capture`).
    pub request_capture: ContextCapability,
}

pub const CONTEXT_ALTERNATIVE: &str = "Start a Claude Code or Codex session to use ivar context.";

const fn capability(state: ContextState, detail: &'static str) -> ContextCapability {
    ContextCapability { state, detail }
}

use ContextState::{Partial, Unknown, Unsupported, Verified};

const NO_CONTEXT: ContextCapability = capability(Unsupported, CONTEXT_ALTERNATIVE);

const UNSUPPORTED_CONTEXT: ContextSupport = ContextSupport {
    static_inventory: NO_CONTEXT,
    telemetry_import: NO_CONTEXT,
    verified_telemetry_version: None,
    instruction_limit_bytes: None,
    gateway_importer: NO_CONTEXT,
    skill_filters: NO_CONTEXT,
    mcp_tool_filters: NO_CONTEXT,
    native_agents: NO_CONTEXT,
    deferred_schemas: NO_CONTEXT,
    request_capture: NO_CONTEXT,
};

/// What the OmniRouter importer covers in M1: usage totals, not tied to a session.
pub const GATEWAY_IMPORTER: ContextCapability = capability(Partial, "opt-in, unattributed totals");

const CLAUDE_CONTEXT: ContextSupport = ContextSupport {
    static_inventory: capability(Verified, "Static inventory of visible context sources"),
    telemetry_import: capability(Verified, "Transcript usage by requestId"),
    verified_telemetry_version: Some(Harness::ClaudeCode.verified_telemetry_version()),
    instruction_limit_bytes: None,
    gateway_importer: GATEWAY_IMPORTER,
    skill_filters: capability(
        Partial,
        "hall skills are linked into the session's `.claude/skills` and none at the hall root; user-level and plugin skills are external and never filtered",
    ),
    mcp_tool_filters: capability(
        Partial,
        "per-server `tools.deny` becomes `permissions.deny` rules in the session's `.claude/settings.local.json`, so the tool is neither shown nor run; a server `allow` list is unsupported and refused for a profile; `alwaysLoad` is not emitted while native deferral is unknown; the guard is unchanged by the filter; only the effect of `permissions.deny` is measured (2.1.358)",
    ),
    native_agents: capability(
        Partial,
        "each profile becomes `.claude/agents/ivar-<profile>.md` in the session's view dir, narrowing the session by `disallowedTools`; a server `allow` list, skills, instruction sources and ivar's tool groups cannot be expressed and are reported per agent; hidden is not blocked, the guard still decides; not runtime-verified",
    ),
    deferred_schemas: capability(
        Unknown,
        "Tool search and deferred schema loading are unverified",
    ),
    request_capture: capability(
        Partial,
        "opt-in local proxy through `ANTHROPIC_BASE_URL`; HTTP requests of `/v1/messages` only, refused when a base URL is already set",
    ),
};

const CODEX_CONTEXT: ContextSupport = ContextSupport {
    telemetry_import: capability(Verified, "Rollout token_count"),
    verified_telemetry_version: Some(Harness::Codex.verified_telemetry_version()),
    // `project_doc_max_bytes`: 32 KiB unless the user's Codex config changes it.
    instruction_limit_bytes: Some(32 * 1024),
    skill_filters: capability(
        Partial,
        "hall skills are linked into the session's `.agents/skills` and none at the hall root; user-level (`~/.agents/skills`) and plugin skills are external and never filtered",
    ),
    mcp_tool_filters: capability(
        Partial,
        "per-server `tools.allow` / `tools.deny` become `enabled_tools` / `disabled_tools` in the session's `.codex/config.toml`; they need a trusted project, otherwise the filter is reported as not applied; hidden is not blocked, the guard still decides; not runtime-verified",
    ),
    native_agents: capability(
        Partial,
        "each profile becomes `.codex/agents/ivar-<profile>.toml` in the session's view dir, narrowing the session by `enabled_tools` / `disabled_tools` and disabled skills; needs a trusted project, otherwise no agent is written; instruction sources and ivar's tool groups cannot be expressed and are reported per agent; hidden is not blocked, the guard still decides; not runtime-verified",
    ),
    request_capture: capability(
        Partial,
        "opt-in local proxy through `-c openai_base_url`; HTTP `/responses` requests only, no WebSocket, refused when a base URL is already set",
    ),
    ..CLAUDE_CONTEXT
};

/// T3 hosts a harness ivar does not launch, so there is no process to point at the proxy.
const T3_REQUEST_CAPTURE: ContextCapability = capability(
    Unsupported,
    "T3 Code launches the harness, so ivar cannot point it at the capture proxy",
);

/// T3 + Claude Code: the hall-wide proxy of `ivar context capture`.
const T3_HALL_CAPTURE: ContextCapability = capability(
    Partial,
    "opt-in hall proxy through `ivar context capture on`: `env.ANTHROPIC_BASE_URL` in the hall's `.claude/settings.local.json`; HTTP `/v1/messages` only; refused when a base URL is already set; not runtime-verified",
);

/// T3 hosts a harness it may configure differently, so ivar writes no agent
/// file for it and fakes no isolation.
const T3_AGENTS: ContextCapability = capability(
    Unsupported,
    "the hosted harness's agent dir is unverified, so no profile agent is written and nothing is isolated",
);

/// One `Support` field per provider-dependent feature. A new field breaks
/// every literal in [`provider_support`] until each provider declares it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderSupport {
    pub session_started: Support,
    pub session_prompted: Support,
    pub session_tool: Support,
    pub session_ended: Support,
    pub cleanup_command: Support,
    pub plan_memory_step: Support,
    pub memory_mcp: Support,
    pub planning_memory: Support,
    pub memory_misses: Support,
    pub memory_review: Support,
    pub memory_brief: Support,
    pub context: ContextSupport,
    /// Second harness option for a provider that can host multiple harnesses.
    pub context_codex: Option<ContextSupport>,
    pub mcp_client_name: &'static str,
}

const FULL: ProviderSupport = ProviderSupport {
    session_started: Support::Supported,
    session_prompted: Support::Supported,
    session_tool: Support::Supported,
    session_ended: Support::Supported,
    cleanup_command: Support::Supported,
    plan_memory_step: Support::Supported,
    memory_mcp: Support::Supported,
    planning_memory: Support::Supported,
    memory_misses: Support::Supported,
    memory_review: Support::Supported,
    memory_brief: Support::Supported,
    context: CLAUDE_CONTEXT,
    context_codex: None,
    mcp_client_name: "claude-code",
};

/// No wildcard arm: a new `Provider` variant fails to compile here.
#[must_use]
pub const fn provider_support(provider: Provider) -> ProviderSupport {
    match provider {
        Provider::ClaudeCode => FULL,
        Provider::T3 => ProviderSupport {
            context: ContextSupport {
                native_agents: T3_AGENTS,
                request_capture: T3_HALL_CAPTURE,
                ..CLAUDE_CONTEXT
            },
            context_codex: Some(ContextSupport {
                native_agents: T3_AGENTS,
                request_capture: T3_REQUEST_CAPTURE,
                ..CODEX_CONTEXT
            }),
            ..FULL
        },
        Provider::Omp => ProviderSupport {
            context: UNSUPPORTED_CONTEXT,
            mcp_client_name: "omp-coding-agent",
            ..FULL
        },
        // Codex's hooks (measured against codex-cli 0.172.0) cover session
        // start and end, prompts and tool calls; it identifies itself to MCP
        // servers as `codex-mcp-client`. It has no project commands.
        Provider::Codex => ProviderSupport {
            cleanup_command: Support::NotSupported(
                "Codex reads custom prompts only from `$CODEX_HOME/prompts`, which every hall on the machine shares, so ivar writes no commands for it; run `ivar feature cleanup` directly",
            ),
            context: CODEX_CONTEXT,
            mcp_client_name: "codex-mcp-client",
            ..FULL
        },
        Provider::OpenCode => ProviderSupport {
            session_ended: Support::NotSupported(
                "OpenCode has no session-end event; session.idle only ends a turn",
            ),
            memory_brief: Support::NotSupported(
                "OpenCode plugins cannot inject context at session start; the MCP instructions ask for the lists instead",
            ),
            context: UNSUPPORTED_CONTEXT,
            mcp_client_name: "opencode",
            ..FULL
        },
    }
}

impl ProviderSupport {
    /// Use the hosted backend when the session identifies it.
    pub const fn context_for(self, harness: Harness) -> ContextSupport {
        match (harness, self.context_codex) {
            (Harness::Codex, Some(context)) => context,
            _ => self.context,
        }
    }
}

/// T3 hosts Claude Code and sends its name, so `claude-code` resolves to
/// `ClaudeCode`; a session's own state tells the two apart.
#[must_use]
pub fn provider_for_client_name(name: &str) -> Option<Provider> {
    Provider::SELECTABLE
        .into_iter()
        .find(|provider| provider_support(*provider).mcp_client_name == name)
}

#[cfg(test)]
#[path = "../../tests/unit/domain/capability.rs"]
mod tests;
