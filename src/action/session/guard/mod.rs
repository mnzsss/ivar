//! The session write guard: determines which files a session may write.
//!
pub use crate::domain::guard::{GuardDecision, GuardOutcome, ToolRequest};
use crate::domain::provider::Provider;
use crate::error::Failure;
use crate::store::layout::Layout;
use camino::{Utf8Path, Utf8PathBuf};

mod decide;
mod global_skills;
mod graph_hint;
mod policy;
mod preferences;
pub(crate) use preferences::opencode_notice;
mod read_only;
mod set;
mod shell;
mod target;
mod usage;

use decide::*;
pub(crate) use decide::{Resolution, decide};
pub(crate) use set::{WritableSet, canonicalize_lenient};
use target::*;
use usage::*;

/// What the guard worked out for one tool call, before any side effect.
struct Evaluation {
    request: ToolRequest,
    cwd: Option<Utf8PathBuf>,
    session_env: Option<crate::action::session::env::SessionEnv>,
    decision: GuardDecision,
    denied_by: Option<&'static str>,
}

/// The hall this call belongs to: the session's, or the one containing cwd.
fn hall_of(evaluation: &Evaluation) -> Option<Layout> {
    match &evaluation.session_env {
        Some(env) => Some(Layout::at(env.hall.clone())),
        None => Layout::discover(evaluation.cwd.as_deref()?).ok().flatten(),
    }
}

/// Run the guard: parse stdin JSON, resolve the session, decide, attach the
/// repository instructions to an allow, and shape the output for the
/// provider.
///
/// `slice` is set only by Claude Code's extra hook entries. They return that
/// slice of the instructions and never a decision, and exit 0 whatever the
/// input: the decision belongs to the entry without `slice`.
///
/// # Errors
///
/// Without `slice`, returns [`Failure`] if `stdin_json` is not a valid hook
/// payload for `provider`.
pub fn guard(
    provider: Provider,
    stdin_json: &str,
    slice: Option<usize>,
) -> Result<GuardOutcome, Failure> {
    guard_with_session(
        provider,
        stdin_json,
        slice,
        std::env::var("IVAR_SESSION_ID").ok(),
        guard_home().as_deref(),
    )
}

fn guard_with_session(
    provider: Provider,
    stdin_json: &str,
    slice: Option<usize>,
    ambient: Option<String>,
    home: Option<&Utf8Path>,
) -> Result<GuardOutcome, Failure> {
    if let Some(index) = slice {
        let context = evaluate(provider, stdin_json, ambient.as_deref(), home)
            .ok()
            .and_then(|evaluation| instructions_for(provider, &evaluation, index));
        return Ok(crate::providers::render_context(
            provider,
            context.as_deref(),
        ));
    }

    let evaluation = evaluate(provider, stdin_json, ambient.as_deref(), home)?;
    if matches!(evaluation.decision, GuardDecision::Allow)
        && is_graph_explore_tool(&evaluation.request.tool)
        && let Some(cwd) = evaluation.cwd.as_deref()
    {
        record_graph_call_at(cwd, evaluation.session_env.as_ref(), ambient.clone());
    }
    if let GuardDecision::Deny { reason } = &evaluation.decision
        && let Some(check) = evaluation.denied_by
        && let Some(cwd) = evaluation.cwd.as_deref()
        && let Some((layout, session_id)) =
            session_layout(cwd, evaluation.session_env.as_ref(), ambient.clone())
    {
        use crate::action::memory::events::{MemoryEventScope, record_guard_denial};

        let scope = MemoryEventScope {
            session_id,
            feature: evaluation
                .session_env
                .as_ref()
                .and_then(|env| env.feature.as_ref())
                .map_or_else(String::new, ToString::to_string),
            ..MemoryEventScope::default()
        };
        record_guard_denial(&layout, &scope, &evaluation.request, reason, check);
    }
    let mut memory_hint = false;
    if let Some(cwd) = evaluation.cwd.as_deref()
        && matches!(evaluation.decision, GuardDecision::Allow)
    {
        if is_memory_query_tool(&evaluation.request.tool) {
            let query = evaluation
                .request
                .input
                .get("query")
                .and_then(serde_json::Value::as_str);
            record_memory_call_at(cwd, evaluation.session_env.as_ref(), ambient.clone(), query);
        }
        if let Some(access) = memory_access(&evaluation.request, cwd) {
            memory_hint = record_memory_access_at(
                cwd,
                evaluation.session_env.as_ref(),
                ambient.clone(),
                &access,
            );
        }
    }
    if let Some(pattern) = &evaluation.request.search_pattern
        && let Some(cwd) = evaluation.cwd.as_deref()
    {
        record_search_miss_at(cwd, evaluation.session_env.as_ref(), ambient, pattern);
    }

    let hint = if memory_hint {
        Some(MEMORY_QUERY_HINT)
    } else if graph_hint::claim(provider, &evaluation) {
        Some(graph_hint::GRAPH_EXPLORE_HINT)
    } else {
        None
    };
    let mut context = with_hint(instructions_for(provider, &evaluation, 0), hint);
    // A full instruction slice leaves no room under Claude Code's limit.
    // The next allowed call can still carry the preference notice.
    let notice = preferences::claim(
        provider,
        &evaluation,
        provider != Provider::OpenCode && context.is_none(),
    );
    context = context.or(notice);
    if matches!(evaluation.decision, GuardDecision::Allow)
        && let Some(warning) = shell::destructive_warning(&evaluation.request)
    {
        context = Some(match context {
            Some(context) => format!("{context}\n\n{warning}"),
            None => warning,
        });
    }
    Ok(crate::providers::render_decision(
        provider,
        &evaluation.decision,
        context.as_deref(),
    ))
}

/// Parse, resolve and decide, with no side effect, so the slice entries can
/// share it without recording graph calls or search misses again. `ambient`
/// is the agent's `IVAR_SESSION_ID`, passed in so tests never touch process
/// env: it names the agent's own session when the cwd is outside its view dir
/// (see `SessionEnv::resolve_for_agent`), unless a write's target lies in a
/// live session's view dir (see `SessionEnv::resolve_for_write`).
fn evaluate(
    provider: Provider,
    stdin_json: &str,
    ambient: Option<&str>,
    home: Option<&Utf8Path>,
) -> Result<Evaluation, Failure> {
    let (tool_request, cwd) = crate::providers::parse_tool_request(provider, stdin_json)?;

    let targets: Vec<Utf8PathBuf> = tool_request
        .targets
        .iter()
        .filter_map(|t| resolve_target(cwd.as_deref(), t))
        .collect();

    // A write names the session it lands in: from a cwd outside every view
    // dir, the session owning the first absolute target beats the ambient
    // id. Reads, and relative targets, keep the agent's own session.
    let global_skills = global_skills::for_write(tool_request.writes, home);
    let owner_target = tool_request
        .writes
        .then(|| tool_request.targets.iter().find(|t| t.is_absolute()))
        .flatten()
        .and_then(|t| resolve_target(cwd.as_deref(), t))
        .filter(|target| {
            !global_skills
                .as_ref()
                .is_some_and(|skills| skills.contains(target))
        });

    let session_env = cwd
        .as_deref()
        .and_then(|cwd| {
            use crate::action::session::env::SessionEnv;
            match owner_target.as_deref() {
                Some(target) => SessionEnv::resolve_for_write(cwd, target, ambient).ok(),
                None => SessionEnv::resolve_for_agent(cwd, ambient).ok(),
            }
        })
        .flatten();
    let mut set = session_env.as_ref().and_then(resolve_writable_set);

    let mut ambiguous_features = None;

    if set.is_none()
        && tool_request.writes
        && let Some(target_path) = tool_request
            .targets
            .iter()
            .filter(|target| target.is_absolute())
            .filter_map(|target| resolve_target(cwd.as_deref(), target))
            .find(|target| {
                !global_skills
                    .as_ref()
                    .is_some_and(|skills| skills.contains(target))
            })
    {
        match resolve_set_by_target(&target_path) {
            TargetResolution::Unique(s) | TargetResolution::SharedHall(s) => {
                set = Some(s);
            }
            TargetResolution::Ambiguous(features) => {
                ambiguous_features = Some(features);
            }
            TargetResolution::None => {}
        }
    }

    let mut relative_denial = None;
    if set.is_none()
        && tool_request.writes
        && let Some(first_rel) = tool_request
            .targets
            .iter()
            .find(|t| !t.is_absolute() && !has_uri_scheme(t.as_str()))
    {
        relative_denial = Some(relative_no_session_reason(first_rel, cwd.as_deref()));
    }

    if let (Some(skills), Some(writable)) = (&global_skills, &mut set) {
        writable.with_global_skills(skills);
    }
    let resolution = fallback_resolution(&set, ambiguous_features, cwd.as_deref(), &targets);

    let global_allow = global_skills::allows_call(
        global_skills.as_ref(),
        &targets,
        tool_request.writes,
        set.is_some(),
        relative_denial.is_some(),
    );
    let (mut decision, denied_by) = decide_call(
        &resolution,
        &tool_request,
        cwd.as_deref(),
        &targets,
        relative_denial,
        global_allow,
        home,
    );
    global_skills::add_detach_guidance(&mut decision, global_skills.as_ref(), &targets);
    Ok(Evaluation {
        request: tool_request,
        cwd,
        session_env,
        decision,
        denied_by,
    })
}

fn decide_call(
    resolution: &Resolution<'_>,
    request: &ToolRequest,
    cwd: Option<&Utf8Path>,
    targets: &[Utf8PathBuf],
    relative_denial: Option<String>,
    global_allow: bool,
    home: Option<&Utf8Path>,
) -> (GuardDecision, Option<&'static str>) {
    let mut decision = relative_denial.map_or_else(
        || decide(resolution, request, targets),
        |reason| GuardDecision::Deny { reason },
    );
    if global_allow {
        decision = GuardDecision::Allow;
    }
    let denied_by = if matches!(decision, GuardDecision::Deny { .. }) {
        Some("path")
    } else if let Some(reason) = policy::check(request, cwd, targets) {
        decision = GuardDecision::Deny { reason };
        Some("policy")
    } else if let Some(reason) = shell::check(request, cwd, home) {
        decision = GuardDecision::Deny { reason };
        Some("shell")
    } else {
        None
    };
    (decision, denied_by)
}

fn fallback_resolution<'a>(
    set: &'a Option<WritableSet>,
    ambiguous_features: Option<Vec<String>>,
    cwd: Option<&Utf8Path>,
    targets: &[Utf8PathBuf],
) -> Resolution<'a> {
    match (set, ambiguous_features) {
        (Some(set), _) => Resolution::Resolved(set),
        (None, Some(features)) => Resolution::Ambiguous { features },
        (None, None) => {
            let context = match (
                cwd.and_then(|path| Layout::discover(path).ok().flatten()),
                targets.first(),
            ) {
                (Some(layout), Some(target)) => feature_context(&layout, target),
                _ => FeatureContext::default(),
            };
            Resolution::Unresolved {
                scoped_scratch_dirs: context.scratch_dirs,
                promoted_feature: context.promoted_feature,
            }
        }
    }
}

#[cfg(test)]
fn guard_home() -> Option<Utf8PathBuf> {
    None
}

#[cfg(not(test))]
fn guard_home() -> Option<Utf8PathBuf> {
    crate::providers::user_home().ok()
}

/// The repository instructions this call carries: only on an allow, only
/// inside a resolved session, and never an error. A failure here must not
/// change or block the decision (R-FAIL-OPEN), so every error becomes `None`.
fn instructions_for(provider: Provider, evaluation: &Evaluation, index: usize) -> Option<String> {
    if !matches!(evaluation.decision, GuardDecision::Allow) {
        return None;
    }
    let env = evaluation.session_env.as_ref()?;
    let cwd = evaluation.cwd.as_deref()?;
    let request = &evaluation.request;
    let paths = super::instructions::touched_paths(&request.input, cwd);
    let agent = request.agent.as_deref().unwrap_or("main");
    let delivered = match (provider, request.call_id.as_deref()) {
        (Provider::ClaudeCode, Some(call_id)) => super::instructions::deliver_slice(
            &env.view_dir,
            provider,
            agent,
            call_id,
            &paths,
            index,
        ),
        _ if index == 0 => super::instructions::deliver(&env.view_dir, provider, agent, &paths),
        _ => Ok(None),
    };
    delivered.ok().flatten()
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/session/guard/mod.rs"]
mod tests;
