mod confine;
mod coordination;
mod instructions;
mod learning_review;
mod observations;
mod page_args;
mod page_number;
mod page_similarity;
mod page_slug;
mod pages;
pub(crate) use pages::written_preference_path;
mod tools;

use std::sync::OnceLock;

use camino::Utf8Path;
use serde_json::{Value, json};

use crate::action::graph::mcp::McpClient;
use crate::action::memory::events::MemoryEventScope;
use crate::action::memory::lint::lint_in;
use crate::action::memory::query::{QueryInput, QueryOrigin, query_in};
use crate::action::memory::review::{confirm_in, review_in};
use crate::action::memory::status::status_in;
use crate::action::session::env::SessionEnv;
use crate::domain::feature::Feature;
use crate::domain::memory_review::Verdict;
use crate::domain::name::FeatureName;
use crate::store::layout::Layout;
use crate::store::memory::page_source::parse_page;

pub use instructions::{CHAT_INSTRUCTION, KIND_DEFINITIONS, MEMORY_INSTRUCTIONS, instructions_for};

const MAX_LIMIT: usize = 20;
const DEFAULT_LIMIT: usize = 10;
const MAX_PAGE_BYTES: u64 = 256 * 1024;
const SIMILAR_TITLE_THRESHOLD: f64 = 0.8;

#[must_use]
pub fn is_memory_tool(name: &str) -> bool {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES
        .get_or_init(|| {
            tool_definitions()
                .iter()
                .filter_map(|tool| tool.get("name").and_then(Value::as_str).map(str::to_owned))
                .collect()
        })
        .iter()
        .any(|known| known == name)
}

#[must_use]
pub fn tool_definitions() -> Vec<Value> {
    let mut tools = tools::definitions();
    tools.extend(coordination::definitions());
    tools.push(learning_review::definition());
    tools
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryCaller {
    pub session: Option<String>,
    pub feature: Option<FeatureName>,
    pub parent_feature: Option<FeatureName>,
    pub provider: String,
    pub owner_key: String,
}

impl From<&MemoryCaller> for MemoryEventScope {
    fn from(caller: &MemoryCaller) -> Self {
        let name =
            |name: &Option<FeatureName>| name.as_ref().map(ToString::to_string).unwrap_or_default();
        Self {
            session_id: caller.session.clone().unwrap_or_default(),
            feature: name(&caller.feature),
            parent_feature: name(&caller.parent_feature),
        }
    }
}

#[must_use]
pub fn caller_for(layout: &Layout, cwd: &Utf8Path, client: Option<&McpClient>) -> MemoryCaller {
    caller_in(
        layout,
        cwd,
        client,
        std::env::var("IVAR_SESSION_ID").ok().as_deref(),
    )
}

fn caller_in(
    layout: &Layout,
    cwd: &Utf8Path,
    client: Option<&McpClient>,
    ambient: Option<&str>,
) -> MemoryCaller {
    let env = SessionEnv::resolve_for_agent(cwd, ambient)
        .ok()
        .flatten()
        .filter(|env| same_hall(&env.hall, layout.root()))
        .or_else(|| ambient.and_then(|id| SessionEnv::from_ambient(layout, id)));
    let feature = env.as_ref().and_then(|env| env.feature.clone());
    let parent_feature = feature
        .as_ref()
        .and_then(|name| Feature::read(layout, name).ok().flatten())
        .and_then(|feature| feature.parent);
    let session = env.as_ref().map(|env| env.session_id.clone());
    let provider = env
        .as_ref()
        .map(|env| env.provider.id().to_owned())
        .or_else(|| client.map(|client| client.provider.clone()))
        .unwrap_or_else(|| "unknown".to_owned());
    let owner_key = session
        .clone()
        .or_else(|| client.map(McpClient::owner_key))
        .unwrap_or_else(|| "unknown:mcp".to_owned());
    MemoryCaller {
        session,
        feature,
        parent_feature,
        provider,
        owner_key,
    }
}

pub(crate) fn same_hall(session_hall: &Utf8Path, root: &Utf8Path) -> bool {
    session_hall == root
        || root
            .canonicalize_utf8()
            .is_ok_and(|root| session_hall == root)
}

/// # Errors
///
/// The message the MCP answer carries as `isError`.
pub fn call(layout: &Layout, name: &str, args: &Value) -> Result<String, String> {
    call_as(layout, name, args, &MemoryCaller::default())
}

/// # Errors
///
/// The message the MCP answer carries as `isError`.
pub fn call_as(
    layout: &Layout,
    name: &str,
    args: &Value,
    caller: &MemoryCaller,
) -> Result<String, String> {
    call_noticed(layout, name, args, caller).map(|(text, _)| text)
}

/// [`call_as`], and the notice that goes in its own block beside the answer:
/// the call came from a server with no session and named no feature, so the
/// review cannot attribute it. The tool's answer is the same either way.
///
/// # Errors
///
/// The message the MCP answer carries as `isError`.
pub fn call_noticed(
    layout: &Layout,
    name: &str,
    args: &Value,
    caller: &MemoryCaller,
) -> Result<(String, Option<String>), String> {
    let text = dispatch(layout, name, args, caller)?;
    Ok((text, unattributed_notice(name, args, caller)))
}

fn unattributed_notice(name: &str, args: &Value, caller: &MemoryCaller) -> Option<String> {
    let named = !matches!(args.get("feature"), None | Some(Value::Null));
    (takes_feature(name) && caller.session.is_none() && caller.feature.is_none() && !named)
        .then(|| {
            format!(
                "`{name}` was not attributed to any feature: this memory server has no session. Pass `feature: <feature>` so `memory_review` counts it."
            )
        })
}

fn dispatch(
    layout: &Layout,
    name: &str,
    args: &Value,
    caller: &MemoryCaller,
) -> Result<String, String> {
    if let Some(result) = coordination::call(layout, name, args, caller) {
        return result;
    }
    let scoped;
    let caller = if takes_feature(name) {
        scoped = scoped_caller(layout, name, args, caller)?;
        &scoped
    } else {
        caller
    };
    match name {
        "memory_query" => query(layout, args, caller),
        "memory_status" => to_text(&status_in(layout).map_err(|failure| failure.what)?.value),
        "memory_read_page" => read_page(layout, args),
        "memory_recent" => observations::recent(layout, args),
        "memory_read_session_observations" => observations::session(layout, args),
        "memory_write_page" => pages::write(layout, args, caller),
        "memory_patch_page" => pages::patch(layout, args, caller),
        "memory_delete_page" => pages::delete(layout, args, caller),
        "memory_lint" => to_text(&json!({ "issues": lint_in(layout) })),
        "memory_review" => review(layout, args, caller),
        "memory_learning_review" => learning_review::call(layout, args),
        other => Err(format!("Unknown tool: {other}")),
    }
}

/// The tools that take an optional `feature` to attribute the call when the
/// server was not started inside a feature session.
fn takes_feature(name: &str) -> bool {
    matches!(
        name,
        "memory_query"
            | "memory_write_page"
            | "memory_patch_page"
            | "memory_delete_page"
            | "memory_review"
    )
}

/// The `memory_usage.session` of a query attributed to `feature` by argument:
/// the server knows no session, so the feature stands in for it.
#[must_use]
pub fn feature_usage_session(feature: &FeatureName) -> String {
    format!("feature:{feature}")
}

/// The caller with its feature taken from the `feature` argument when the
/// server is not bound to one. A bound feature wins, and a different argument
/// is an error naming both.
fn scoped_caller(
    layout: &Layout,
    tool: &str,
    args: &Value,
    caller: &MemoryCaller,
) -> Result<MemoryCaller, String> {
    let requested = match args.get("feature") {
        None | Some(Value::Null) => return Ok(caller.clone()),
        Some(Value::String(requested)) => requested,
        Some(_) => return Err(format!("`feature` of `{tool}` must be a string")),
    };
    let requested = FeatureName::new(requested.as_str())
        .map_err(|error| format!("`feature` of `{tool}` is not a feature name: {error}"))?;
    if let Some(bound) = &caller.feature {
        return if *bound == requested {
            Ok(caller.clone())
        } else {
            Err(format!(
                "`{tool}` got feature `{requested}`, but this session is bound to feature `{bound}`; drop `feature` or pass `{bound}`"
            ))
        };
    }
    let feature = Feature::read_or_not_found(layout, &requested).map_err(|failure| failure.what)?;
    Ok(MemoryCaller {
        feature: Some(requested),
        parent_feature: feature.parent,
        ..caller.clone()
    })
}

#[derive(serde::Deserialize)]
struct StaleVerdict {
    path: String,
    verdict: Verdict,
}

fn review(layout: &Layout, args: &Value, caller: &MemoryCaller) -> Result<String, String> {
    let feature = caller.feature.as_ref().ok_or(
        "memory_review needs a feature: pass the `feature` argument, or run it from a session opened with `ivar session connect <feature>`",
    )?;
    let confirm = args
        .get("confirm")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let report = if confirm {
        let verdicts = match args.get("stale") {
            None => Vec::new(),
            Some(stale) => serde_json::from_value::<Vec<StaleVerdict>>(stale.clone())
                .map_err(|error| format!("`stale` must be a list of {{path, verdict}} with verdict `updated` or `still_valid`: {error}"))?
                .into_iter()
                .map(|entry| (entry.path, entry.verdict))
                .collect::<Vec<_>>(),
        };
        confirm_in(layout, &MemoryEventScope::from(caller), feature, &verdicts, string_arg(args, "not_required"))
    } else {
        review_in(layout, feature)
    }
    .map_err(|failure| failure.what)?;
    to_text(&report.value)
}

fn to_text<T: serde::Serialize>(value: &T) -> Result<String, String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

fn string_arg(args: &Value, key: &str) -> Option<String> {
    args.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn query(layout: &Layout, args: &Value, caller: &MemoryCaller) -> Result<String, String> {
    let session = caller
        .session
        .clone()
        .or_else(|| caller.feature.as_ref().map(feature_usage_session));
    let text = match args.get("query") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(text)) => text.clone(),
        Some(_) => return Err("`query` must be text".to_owned()),
    };
    let kinds = args
        .get("kind")
        .and_then(Value::as_array)
        .map(|kinds| {
            kinds
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let limit = args
        .get("limit")
        .and_then(Value::as_u64)
        .map_or(DEFAULT_LIMIT, |n| {
            usize::try_from(n).map_or(MAX_LIMIT, |n| n.min(MAX_LIMIT))
        });
    let input = QueryInput {
        text,
        kinds,
        tier: string_arg(args, "tier"),
        tag: string_arg(args, "tag"),
        limit,
        include_expired: args
            .get("include_expired")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        explain: false,
    };
    to_text(
        &query_in(
            layout,
            &input,
            &QueryOrigin {
                source: "mcp",
                session,
            },
        )
        .map_err(|failure| failure.what)?
        .value,
    )
}

fn read_page(layout: &Layout, args: &Value) -> Result<String, String> {
    let rel = string_arg(args, "path").ok_or("`memory_read_page` needs `path`")?;
    let path = confine::resolve_readable(layout, &rel)?;
    let metadata =
        std::fs::metadata(&path).map_err(|error| format!("could not read `{rel}`: {error}"))?;
    if !metadata.is_file() {
        return Err(format!("`{rel}` is not a regular file"));
    }
    if metadata.len() > MAX_PAGE_BYTES {
        return Err(format!("`{rel}` is larger than 256 KiB and was not read"));
    }
    let source = std::fs::read_to_string(&path)
        .map_err(|error| format!("could not read `{rel}`: {error}"))?;
    let page = parse_page(&rel, &source).map_err(|issues| {
        let messages: Vec<&str> = issues.iter().map(|issue| issue.message.as_str()).collect();
        format!("`{rel}` is not a valid page: {}", messages.join("; "))
    })?;
    to_text(&json!({
        "path": rel,
        "kind": page.kind.as_str(),
        "title": page.title,
        "tags": page.meta.tags,
        "pinned": page.meta.pinned,
        "relations": page
            .meta
            .relations
            .iter()
            .map(|relation| json!({"type": relation.kind, "target": relation.target}))
            .collect::<Vec<_>>(),
        "repos": page.meta.repos,
        "required": page.meta.required,
        "expires_at": page.meta.expires_at,
        "body": page.body,
    }))
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_observations.rs"]
mod observation_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_pages.rs"]
mod page_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_pages_replace.rs"]
mod page_replace_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_pages_patch.rs"]
mod page_patch_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_pages_delete.rs"]
mod page_delete_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_pages_confine.rs"]
mod page_confine_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_page_tools.rs"]
mod page_tool_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_preferences.rs"]
mod preference_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_preference_fields.rs"]
mod preference_field_tests;

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_learning_review.rs"]
mod learning_review_tests;
