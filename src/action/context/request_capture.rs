//! Request captures read back: what the provider reported against what ivar
//! estimates for the same body, which captured tools the session's profile
//! denies, and whether tool schemas were deferred.
//!
//! "Capture" here is the request capture of ADR-0018, not the hook event
//! capture of memory observations. Content is read for the moment of the
//! comparison and never stored: only numbers and tool names leave this module.

use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::action::session::env::SessionEnv;
use crate::domain::context::profile::{self, Layers, Resolved, Selection};
use crate::domain::context::tool_filter::claude_rule;
use crate::domain::finding::{Evidence, EvidenceMethod, Finding, Severity};
use crate::domain::name::SessionId;
use crate::domain::session::SessionState;
use crate::error::WriteHuman;
use crate::infra::tokenize::{self, Family};
use crate::store::captures;
use crate::store::layout::Layout;
use crate::store::local_overlay;
use crate::store::manifest::Manifest;
use crate::store::memory::context as snapshots;

use super::profile::resolved_for_view;
use super::report::{Count, Range};

/// The code of a captured tool the profile denies.
pub(crate) const DENIED_TOOL: &str = "context.capture_denied_tool";

/// What the denied-tools comparison says when the profile cannot be trusted.
pub(crate) const PROFILE_CHANGED: &str = "unavailable: profile changed since the session started";

/// The body fields that go to the model: Claude's `system`, `tools` and
/// `messages`, and the Responses API's `instructions`, `tools` and `input`.
const MODEL_FIELDS: [&str; 5] = ["system", "instructions", "tools", "messages", "input"];

/// Whether `value` lies inside the estimated range.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Within {
    #[serde(rename = "within")]
    Inside,
    Outside,
    Unknown,
}

impl Within {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inside => "within",
            Self::Outside => "outside",
            Self::Unknown => "unknown",
        }
    }
}

/// An estimate, or `unknown`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Estimate(pub Option<Range>);

impl Serialize for Estimate {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            Some(range) => range.serialize(s),
            None => s.serialize_str("unknown"),
        }
    }
}

/// How the request carried its tool schemas.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Schemas {
    #[serde(rename = "deferred")]
    Deferred,
    #[serde(rename = "not deferred")]
    NotDeferred,
    #[serde(rename = "unknown")]
    Unknown,
}

impl Schemas {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Deferred => "deferred",
            Self::NotDeferred => "not deferred",
            Self::Unknown => "unknown",
        }
    }
}

/// Estimated input tokens of one captured request by class. Each is `unknown`
/// when the model has no tokenizer family or the body lacks the field. Only
/// counts are kept: the text they were measured on is dropped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ClassTokens {
    /// The `system` (or `instructions`) field.
    pub system: Estimate,
    /// Tool schemas of the harness's own tools.
    pub native_tool_schema: Estimate,
    /// Tool schemas of MCP servers (`mcp__<server>__<tool>`).
    pub mcp_tool_schema: Estimate,
    /// Output of hooks, which the harness injects as system reminders.
    pub hook_output: Estimate,
}

/// One captured request next to what its response reported.
#[derive(Debug, Clone, Serialize)]
pub struct CapturedRequest {
    /// The capture's file stem, which orders requests in time.
    pub capture: String,
    pub provider: String,
    pub model: Option<String>,
    /// Input tokens the provider reported, or `unknown`. Never zero for a
    /// missing or malformed usage.
    pub reported: Count,
    /// ivar's approximate estimate for the same body, or `unknown`.
    pub estimated: Estimate,
    pub within_estimate: Within,
    /// The estimate split by class.
    pub classes: ClassTokens,
    /// Tools sent with a full schema.
    pub tools_with_schema: u64,
    pub tools: u64,
    pub tool_search: bool,
    pub schemas: Schemas,
}

/// Whether the denied-tools comparison could be made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DeniedTools {
    /// `checked`, or why it is unavailable.
    pub status: String,
    pub tools: Vec<String>,
}

/// The captured section of one session.
#[derive(Debug, Clone, Serialize)]
pub struct CapturedSession {
    /// The ivar session id.
    pub session: String,
    /// The native session whose request-ids matched, for sections no ivar
    /// session owns.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub native_session: String,
    /// The comparison is approximate: estimates are ranges of an uncalibrated
    /// factor.
    pub approximate: bool,
    pub requests: Vec<CapturedRequest>,
    pub denied_tools: DeniedTools,
    pub findings: Vec<Finding>,
}

/// One request capture, parsed. Only what the comparisons need.
pub(crate) struct Sample {
    pub capture: String,
    pub provider: String,
    pub model: Option<String>,
    pub family: Option<Family>,
    /// `None`: body not JSON, not decoded or not UTF-8.
    pub body_text: Option<String>,
    pub reported: Option<u64>,
    pub tool_names: Vec<String>,
    pub tools: u64,
    pub tools_with_schema: u64,
    pub tool_search: bool,
    pub classes: ClassTokens,
}

/// Every parsed request capture of `id`, oldest first. Unreadable captures are
/// skipped: they are not evidence of anything.
pub(crate) fn samples(layout: &Layout, id: &SessionId) -> Vec<(PathBuf, Sample)> {
    sample_iter(layout, id).collect()
}

/// Like [`samples`], but parses one capture at a time, so a caller that keeps
/// only a summary never holds more than one body.
fn sample_iter(layout: &Layout, id: &SessionId) -> impl Iterator<Item = (PathBuf, Sample)> {
    sample_iter_where(layout, id, |_| true)
}

/// [`sample_iter`] for the captures whose envelope `keep` accepts.
fn sample_iter_where(
    layout: &Layout,
    id: &SessionId,
    keep: impl Fn(&Value) -> bool + 'static,
) -> impl Iterator<Item = (PathBuf, Sample)> {
    captures::list_files(layout, id)
        .unwrap_or_default()
        .into_iter()
        .filter_map(move |path| load_sample(path, &keep))
}

/// The sample of one `*.request.json` capture whose envelope `keep` accepts.
fn load_sample(path: PathBuf, keep: &impl Fn(&Value) -> bool) -> Option<(PathBuf, Sample)> {
    let name = path.file_name()?.to_str()?;
    let stem = name.strip_suffix(".request.json")?.to_owned();
    let envelope: Value = serde_json::from_slice(&captures::read_file(&path).ok()?).ok()?;
    if !keep(&envelope) {
        return None;
    }
    let response = path.with_file_name(format!("{stem}.response.txt"));
    let response = captures::read_file(&response).ok();
    Some((path, parse(&stem, &envelope, response.as_deref())))
}

/// The response `request-id` of every retained capture, in directory order.
/// Built once per report so each native session is a lookup, not a rescan.
pub(crate) struct RequestIndex(Vec<(String, PathBuf)>);

impl RequestIndex {
    pub(crate) fn build(layout: &Layout) -> Self {
        let mut entries = Vec::new();
        for id in retained_sessions(layout) {
            for path in captures::list_files(layout, &id).unwrap_or_default() {
                let is_request = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(".request.json"));
                if !is_request {
                    continue;
                }
                let Some(envelope) = captures::read_file(&path)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                else {
                    continue;
                };
                if let Some(rid) = envelope
                    .pointer("/meta/response_request_id")
                    .and_then(Value::as_str)
                {
                    entries.push((rid.to_owned(), path));
                }
            }
        }
        Self(entries)
    }
}

fn parse(stem: &str, envelope: &Value, response: Option<&[u8]>) -> Sample {
    let field = |path: &str| envelope.pointer(path);
    let provider = field("/meta/provider")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let complete = field("/meta/complete").and_then(Value::as_bool) == Some(true);
    let status_ok = field("/meta/status")
        .and_then(Value::as_u64)
        .is_some_and(|status| (200..300).contains(&status));
    let body = field("/body").and_then(Value::as_object);
    let model = body
        .and_then(|b| b.get("model"))
        .and_then(Value::as_str)
        .filter(|m| !m.is_empty())
        .map(str::to_owned);
    let family = model
        .as_deref()
        .map(|m| tokenize::plan(m).basis.family)
        .filter(|family| *family != Family::Local);
    let body_text = body.map(|b| {
        let fields: Map<String, Value> = MODEL_FIELDS
            .iter()
            .filter_map(|key| b.get(*key).map(|v| ((*key).to_owned(), v.clone())))
            .collect();
        canonical(&Value::Object(fields)).to_string()
    });
    let reported = if complete && status_ok {
        response
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|text| reported_input(&provider, text))
    } else {
        None
    };
    let tools: Vec<&Value> = body
        .and_then(|b| b.get("tools"))
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    let classes = match (&model, family, body) {
        (Some(model), Some(_), Some(body)) => class_tokens(model, body),
        _ => ClassTokens::default(),
    };
    Sample {
        capture: stem.to_owned(),
        provider,
        model,
        family,
        body_text,
        reported,
        tool_names: tools
            .iter()
            .filter_map(|t| t.get("name")?.as_str().map(str::to_owned))
            .collect(),
        tools: tools.len() as u64,
        tools_with_schema: tools.iter().filter(|t| has_full_schema(t)).count() as u64,
        tool_search: tools.iter().any(|t| is_tool_search(t)),
        classes,
    }
}

/// Estimate each class of `body`.
fn class_tokens(model: &str, body: &Map<String, Value>) -> ClassTokens {
    let tokens = |text: &str| {
        let t = tokenize::estimate(model, text);
        Estimate(Some(Range {
            min: t.min,
            max: t.max,
        }))
    };
    let of = |values: &[&Value]| {
        if values.is_empty() {
            return Estimate(None);
        }
        let text = values
            .iter()
            .map(|v| canonical(v).to_string())
            .collect::<Vec<_>>()
            .join("\n");
        tokens(&text)
    };
    let system: Vec<&Value> = ["system", "instructions"]
        .iter()
        .filter_map(|key| body.get(*key))
        .collect();
    let (mcp, native): (Vec<&Value>, Vec<&Value>) = body
        .get("tools")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .partition(|t| {
            t.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| n.starts_with("mcp__"))
        });
    let mut hooks = Vec::new();
    for key in ["messages", "input"] {
        if let Some(items) = body.get(key).and_then(Value::as_array) {
            items.iter().for_each(|m| collect_hook_text(m, &mut hooks));
        }
    }
    let hooks: Vec<Value> = hooks.into_iter().map(Value::String).collect();
    let hooks: Vec<&Value> = hooks.iter().collect();
    ClassTokens {
        system: of(&system),
        native_tool_schema: of(&native),
        mcp_tool_schema: of(&mcp),
        hook_output: of(&hooks),
    }
}

/// The text blocks of `message` that carry hook output: a system reminder
/// whose first line names a hook, as Claude Code writes them.
fn collect_hook_text(message: &Value, out: &mut Vec<String>) {
    let content = message.get("content").unwrap_or(message);
    let blocks: Vec<&Value> = match content {
        Value::Array(items) => items.iter().collect(),
        other => vec![other],
    };
    for block in blocks {
        let text = block
            .as_str()
            .or_else(|| block.get("text").and_then(Value::as_str));
        if let Some(text) = text.filter(|t| is_hook_reminder(t)) {
            out.push(text.to_owned());
        }
    }
}

/// Whether `text` is a `<system-reminder>` of a hook, such as
/// `SessionStart:startup hook success` or `UserPromptSubmit hook additional context`.
pub(crate) fn is_hook_reminder(text: &str) -> bool {
    let Some(rest) = text.trim_start().strip_prefix("<system-reminder>") else {
        return false;
    };
    let first = rest.trim_start().lines().next().unwrap_or_default();
    [
        "hook success",
        "hook additional context",
        "hook blocking error",
        "hook stopped",
    ]
    .iter()
    .any(|marker| first.contains(marker))
}

/// `value` with every object's keys sorted, so the text sampled does not
/// depend on whether serde_json keeps insertion order.
fn canonical(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_by(|a, b| a.0.cmp(b.0));
            Value::Object(
                entries
                    .into_iter()
                    .map(|(k, v)| (k.clone(), canonical(v)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical).collect()),
        other => other.clone(),
    }
}

fn has_full_schema(tool: &Value) -> bool {
    tool.get("defer_loading").and_then(Value::as_bool) != Some(true)
        && ["input_schema", "parameters"].iter().any(|key| {
            tool.get(*key)
                .and_then(Value::as_object)
                .is_some_and(|o| !o.is_empty())
        })
}

fn is_tool_search(tool: &Value) -> bool {
    ["name", "type"].iter().any(|key| {
        tool.get(*key)
            .and_then(Value::as_str)
            .is_some_and(|v| v.to_lowercase().replace('_', "").contains("toolsearch"))
    })
}

/// The input tokens a response reported, or `None` when it did not say.
fn reported_input(provider: &str, text: &str) -> Option<u64> {
    let events = events(text);
    match provider {
        "anthropic" => anthropic_input(&events),
        "openai" => openai_input(&events),
        _ => None,
    }
}

/// The JSON values of a response: its `data:` lines when it streamed, else the
/// whole body.
fn events(text: &str) -> Vec<Value> {
    let streamed: Vec<Value> = text
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .filter_map(|data| serde_json::from_str(data.trim()).ok())
        .collect();
    if !streamed.is_empty() {
        return streamed;
    }
    serde_json::from_str(text).into_iter().collect()
}

/// `input_tokens + cache_read_input_tokens + cache_creation_input_tokens`,
/// from `message_start` and then the final `message_delta`, which overrides.
fn anthropic_input(events: &[Value]) -> Option<u64> {
    const KEYS: [&str; 3] = [
        "input_tokens",
        "cache_read_input_tokens",
        "cache_creation_input_tokens",
    ];
    fn absorb<'a>(usage: &mut [Option<&'a Value>; 3], seen: &mut bool, source: &'a Value) {
        if let Some(object) = source.as_object() {
            *seen = true;
            for (slot, key) in usage.iter_mut().zip(KEYS) {
                if let Some(value) = object.get(key) {
                    *slot = Some(value);
                }
            }
        }
    }
    let mut usage: [Option<&Value>; 3] = [None; 3];
    let mut seen = false;
    for event in events {
        let kind = event.get("type").and_then(Value::as_str);
        let source = match kind {
            Some("message_start") => event.pointer("/message/usage"),
            Some("message_delta") => event.get("usage"),
            // A non-streamed response is one typeless message; a typeless
            // event among streamed ones is not the message.
            None if events.len() == 1 => event.get("usage"),
            None => None,
            Some(_) => None,
        };
        if let Some(source) = source {
            absorb(&mut usage, &mut seen, source);
        }
    }
    if !seen {
        return None;
    }
    let input = usage[0]?.as_u64()?;
    // A cache field a response leaves out was not used; one it malforms is unknown.
    let cache = |value: Option<&Value>| value.map_or(Some(0), Value::as_u64);
    input
        .checked_add(cache(usage[1])?)?
        .checked_add(cache(usage[2])?)
}

/// `usage.input_tokens` of the `response.completed` event.
fn openai_input(events: &[Value]) -> Option<u64> {
    events
        .iter()
        .find(|event| event.get("type").and_then(Value::as_str) == Some("response.completed"))
        .and_then(|event| {
            event
                .pointer("/response/usage/input_tokens")
                .or_else(|| event.pointer("/usage/input_tokens"))
                .and_then(Value::as_u64)
        })
}

/// ivar's estimate for the request body, as a range.
fn estimate(sample: &Sample) -> Option<Range> {
    let (model, text) = (sample.model.as_deref()?, sample.body_text.as_deref()?);
    sample.family?;
    let tokens = tokenize::estimate(model, text);
    Some(Range {
        min: tokens.min,
        max: tokens.max,
    })
}

fn request(sample: &Sample) -> CapturedRequest {
    let estimated = estimate(sample);
    let within_estimate = match (sample.reported, estimated) {
        (Some(n), Some(r)) if (r.min..=r.max).contains(&n) => Within::Inside,
        (Some(_), Some(_)) => Within::Outside,
        _ => Within::Unknown,
    };
    CapturedRequest {
        capture: sample.capture.clone(),
        provider: sample.provider.clone(),
        model: sample.model.clone(),
        reported: Count(sample.reported),
        estimated: Estimate(estimated),
        within_estimate,
        classes: sample.classes,
        tools_with_schema: sample.tools_with_schema,
        tools: sample.tools,
        tool_search: sample.tool_search,
        schemas: schemas(sample),
    }
}

fn schemas(sample: &Sample) -> Schemas {
    if sample.tool_search && sample.tools_with_schema < sample.tools {
        Schemas::Deferred
    } else if !sample.tool_search && sample.tools_with_schema == sample.tools && sample.tools > 0 {
        Schemas::NotDeferred
    } else {
        Schemas::Unknown
    }
}

/// The profile the session ran under, or `None` when that cannot be told.
///
/// The session record names it while the view dir lives; once it is gone the
/// snapshot's hash picks the one resolvable profile that hashes alike (none when two do). Either
/// way the hash must match the snapshot taken at start, so a profile that
/// changed since (or `reconnect --profile`) is never guessed.
fn session_profile(
    layout: &Layout,
    manifest: &Manifest,
    conn: &rusqlite::Connection,
    id: &SessionId,
) -> Option<Resolved> {
    let (header, _) = snapshots::load(conn, id.as_str()).ok().flatten()?;
    let record = SessionEnv::from_ambient(layout, id.as_str())
        .and_then(|env| SessionState::read(&env.view_dir).ok().flatten());
    if let Some(state) = record {
        let resolved = resolved_for_view(layout, manifest, state.profile()).ok()?;
        return (resolved.hash == header.profile_hash).then_some(resolved);
    }
    let layers = Layers {
        hall: manifest.context_profiles(),
        local: local_overlay::read(layout).ok()?,
    };
    let mut matches = std::iter::once(None)
        .chain(layers.names().into_iter().map(Some))
        .filter_map(|name| match name {
            None => resolved_for_view(layout, manifest, None).ok(),
            Some(name) => profile::resolve(&layers, Some(&name)).ok(),
        })
        .filter(|resolved| resolved.hash == header.profile_hash);
    let first = matches.next()?;
    // Two profiles that hash alike cannot say which one the session ran under.
    matches.next().is_none().then_some(first)
}

/// The tools of `tool_names` the profile's MCP selections deny, by exact name.
fn denied(profile: &Resolved, manifest: &Manifest, tool_names: &[String]) -> Vec<String> {
    let hall = manifest.name();
    let mut found = Vec::new();
    for (server, tracked) in &profile.mcp {
        let Some(def) = manifest.mcp_servers().iter().find(|s| &s.name == server) else {
            continue;
        };
        let materialised = def.materialised_name(hall);
        match &tracked.value {
            Selection::Deny(names) => {
                for tool in names {
                    let spelled = claude_rule(&materialised, tool);
                    if tool_names.contains(&spelled) {
                        found.push(spelled);
                    }
                }
            }
            Selection::Allow(names) => {
                let prefix = claude_rule(&materialised, "");
                let allowed: Vec<String> = names
                    .iter()
                    .map(|tool| claude_rule(&materialised, tool))
                    .collect();
                found.extend(
                    tool_names
                        .iter()
                        .filter(|t| t.starts_with(&prefix) && !allowed.contains(t))
                        .cloned(),
                );
            }
        }
    }
    found.sort();
    found.dedup();
    found
}

/// Summarize each capture as it is parsed and drop its body.
fn summarize(
    samples: impl Iterator<Item = (PathBuf, Sample)>,
) -> Vec<(String, Vec<String>, CapturedRequest)> {
    samples
        .map(|(path, sample)| {
            let file = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_owned();
            (file, sample.tool_names.clone(), request(&sample))
        })
        .collect()
}

/// The captured section of a native session: the captures of every retained
/// proxy directory whose response `request-id` is one of `request_ids`.
/// No ivar session owns them, so the profile comparison is unavailable.
pub(crate) fn section_for_requests(
    index: &RequestIndex,
    native_session: &str,
    request_ids: &BTreeSet<String>,
) -> Option<CapturedSession> {
    if request_ids.is_empty() {
        return None;
    }
    let parsed = summarize(
        index
            .0
            .iter()
            .filter(|(rid, _)| request_ids.contains(rid))
            .filter_map(|(_, path)| load_sample(path.clone(), &|_| true)),
    );
    if parsed.is_empty() {
        return None;
    }
    // Captures keep their per-directory order; sequence prefixes from
    // different proxy sessions are not comparable.
    Some(CapturedSession {
        session: String::new(),
        native_session: native_session.to_owned(),
        approximate: true,
        requests: parsed.into_iter().map(|(_, _, r)| r).collect(),
        denied_tools: DeniedTools {
            status: "unavailable: no ivar session owns the profile".to_owned(),
            tools: Vec::new(),
        },
        findings: Vec::new(),
    })
}

/// The captured section of `id`, or `None` when it has no request captures.
pub(crate) fn section(
    layout: &Layout,
    manifest: &Manifest,
    conn: &rusqlite::Connection,
    id: &SessionId,
) -> Option<CapturedSession> {
    let parsed = summarize(sample_iter(layout, id));
    if parsed.is_empty() {
        return None;
    }
    let profile = session_profile(layout, manifest, conn, id);
    let mut findings = Vec::new();
    let mut listed = Vec::new();
    if let Some(profile) = &profile {
        for (file, tool_names, _) in &parsed {
            for tool in denied(profile, manifest, tool_names) {
                let file = file.clone();
                findings.push(
                    Finding::with_severity(
                        Severity::Warning,
                        DENIED_TOOL,
                        tool.clone(),
                        format!(
                            "The captured request {file} sent `{tool}`, which profile `{}` denies, so the model could see a tool the profile hides.",
                            profile.name
                        ),
                        "Check that the session's filters reached the harness, or start a new session under the profile.",
                    )
                    .with_evidence(Evidence::new(
                        EvidenceMethod::Exact,
                        [],
                        [tool.clone(), file],
                    )),
                );
                listed.push(tool);
            }
        }
    }
    listed.sort();
    listed.dedup();
    let denied_tools = if profile.is_some() {
        DeniedTools {
            status: "checked".to_owned(),
            tools: listed,
        }
    } else {
        DeniedTools {
            status: PROFILE_CHANGED.to_owned(),
            tools: Vec::new(),
        }
    };
    Some(CapturedSession {
        session: id.as_str().to_owned(),
        native_session: String::new(),
        approximate: true,
        requests: parsed.into_iter().map(|(_, _, r)| r).collect(),
        denied_tools,
        findings,
    })
}

/// The session ids of every retained capture directory.
pub(crate) fn retained_sessions(layout: &Layout) -> Vec<SessionId> {
    captures::list(layout)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|path| SessionId::new(path.file_name()?.to_str()?).ok())
        .collect()
}

/// One usable calibration sample: numbers only.
pub(crate) struct Calibration {
    pub family: &'static str,
    pub reported: u64,
    pub o200k: u64,
    pub current: Range,
}

/// What one capture gives calibration: a sample, or the family it is excluded
/// from (`unknown` when nothing says).
pub(crate) fn calibration(sample: &Sample) -> Result<Calibration, &'static str> {
    let label = sample.family.map_or_else(
        || match sample.provider.as_str() {
            "anthropic" => "anthropic",
            "openai" => "openai",
            _ => "unknown",
        },
        Family::as_str,
    );
    let (Some(model), Some(text), Some(reported), Some(_)) = (
        sample.model.as_deref(),
        sample.body_text.as_deref(),
        sample.reported,
        sample.family,
    ) else {
        return Err(label);
    };
    let o200k = tokenize::o200k_count(text);
    if o200k == 0 {
        return Err(label);
    }
    let tokens = tokenize::estimate(model, text);
    Ok(Calibration {
        family: label,
        reported,
        o200k,
        current: Range {
            min: tokens.min,
            max: tokens.max,
        },
    })
}

impl WriteHuman for CapturedSession {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        writeln!(
            w,
            "Captured requests of session {} (approximate: estimates are uncalibrated ranges)",
            self.session
        )?;
        for r in &self.requests {
            let estimated = r
                .estimated
                .0
                .map_or_else(|| "unknown".to_owned(), |e| format!("{}-{}", e.min, e.max));
            writeln!(
                w,
                "  {}: reported {}, estimated {estimated}, {}",
                r.capture,
                r.reported,
                r.within_estimate.as_str()
            )?;
            let class = |e: Estimate| {
                e.0.map_or_else(|| "unknown".to_owned(), |e| format!("{}-{}", e.min, e.max))
            };
            writeln!(
                w,
                "    classes: system {}, native tool schemas {}, MCP tool schemas {}, hook output {}",
                class(r.classes.system),
                class(r.classes.native_tool_schema),
                class(r.classes.mcp_tool_schema),
                class(r.classes.hook_output)
            )?;
            writeln!(
                w,
                "    tool schemas: {} ({} of {} tools with a full schema, tool search {})",
                r.schemas.as_str(),
                r.tools_with_schema,
                r.tools,
                if r.tool_search { "present" } else { "absent" }
            )?;
        }
        if self.denied_tools.status == "checked" {
            writeln!(w, "  denied tools sent: {}", self.denied_tools.tools.len())?;
        } else {
            writeln!(w, "  denied tools: {}", self.denied_tools.status)?;
        }
        for f in &self.findings {
            writeln!(w, "  {} [{:?}] {}", f.code, f.severity, f.message)?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/context/request_capture.rs"]
mod tests;
