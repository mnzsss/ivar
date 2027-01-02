use camino::Utf8PathBuf;
use serde::Deserialize;

use crate::domain::guard::{GuardDecision, GuardOutcome, ToolRequest};
use crate::error::Failure;

/// OMP hook input, as the embedded hook actually sends it
/// (`src/providers/omp/hook.rs`): `{ tool, args, cwd, session, agent }`. It is the OpenCode
/// wire shape, because the hook was written to it — the field names OMP uses
/// internally (`toolName`, `input`) are translated JS-side before the spawn.
#[derive(Debug, Deserialize)]
pub(crate) struct OmpHookInput {
    pub(crate) tool: String,
    #[serde(default)]
    pub(crate) args: serde_json::Value,
    pub(crate) cwd: Option<Utf8PathBuf>,
    #[serde(default)]
    session: Option<String>,
    /// The calling agent (`ctx.agent.id`), so each subagent gets its own
    /// instruction-delivery state. Absent from older hooks.
    #[serde(default)]
    pub(crate) agent: Option<String>,
}

pub(crate) fn parse_tool_request(
    stdin_json: &str,
) -> Result<(ToolRequest, Option<Utf8PathBuf>), Failure> {
    let input: OmpHookInput = serde_json::from_str(stdin_json)
        .map_err(|e| Failure::blocked("guard.parse", format!("invalid OMP hook JSON: {e}")))?;
    let extracted = super::targets::extract(&input.tool, &input.args);
    Ok((
        ToolRequest {
            search_pattern: crate::providers::extract_search_pattern(&input.tool, &input.args),
            tool: input.tool,
            targets: extracted.targets,
            writes: extracted.writes,
            input: input.args,
            agent: crate::providers::conversation_agent(input.session.as_deref(), input.agent),
            call_id: None,
        },
        input.cwd,
    ))
}

/// The hook detects a block by `execFileSync` throwing, which happens only on
/// a non-zero exit, and reads the reason from stdout. So deny must exit
/// non-zero with the bare reason on stdout — the same shape OpenCode uses.
/// A JSON `{"block":true}` body with exit 0 would be silently ignored: the
/// hook would never enter its `catch`, and every denied write would proceed.
/// On allow, stdout is the repository instructions (empty when none).
pub(crate) fn render_decision(decision: &GuardDecision, context: Option<&str>) -> GuardOutcome {
    match decision {
        GuardDecision::Allow => GuardOutcome {
            body: context.unwrap_or_default().to_owned(),
            exit_zero: true,
        },
        GuardDecision::Deny { reason } => GuardOutcome {
            body: reason.clone(),
            exit_zero: false,
        },
    }
}
