//! The first request of a session split into classes. The start snapshot only
//! explains what ivar loaded; tool schemas, hook output and the harness's own
//! system prompt reach the model from elsewhere. A request capture (ADR 0018)
//! or the transcript says how much each was, and what neither accounts for is
//! labelled as the harness system prompt. Only counts leave this module.

use std::fs::File;
use std::io::{BufRead, BufReader};

use serde::Serialize;

use crate::domain::context::usage::Harness;
use crate::infra::tokenize;
use crate::providers;

use super::report::{Range, Session};
use super::request_capture::{CapturedSession, Estimate};
use super::usage::{self, Roots};

/// A class of the first request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    NativeToolSchema,
    McpToolSchema,
    HookOutput,
}

impl Class {
    fn label(self) -> &'static str {
        match self {
            Self::NativeToolSchema => "native tool schemas",
            Self::McpToolSchema => "MCP tool schemas",
            Self::HookOutput => "hook output",
        }
    }
}

/// One class of the first request.
#[derive(Debug, Clone, Serialize)]
pub struct ClassShare {
    /// `native_tool_schema`, `mcp_tool_schema` or `hook_output`.
    pub class: Class,
    /// An estimate: a range of an uncalibrated factor.
    pub tokens: Range,
    /// What measured it: `capture` or `transcript`.
    pub source: &'static str,
}

/// The first request of the main agent, by class.
#[derive(Debug, Clone, Serialize)]
pub struct FirstRequest {
    pub observed: u64,
    pub classes: Vec<ClassShare>,
    /// What the classes do not explain: the harness's system prompt and
    /// whatever else it sends. Measured as the remainder, never estimated.
    pub harness_system: Range,
}

/// The split of `session`'s first request, or `None` when nothing measured a
/// class of it.
pub(super) fn of(
    session: &Session,
    captured: &[CapturedSession],
    roots: &Roots,
) -> Option<FirstRequest> {
    // Rows are not promised to be in time order: the first request is the
    // main-agent one with the earliest timestamp (rows without one last, and
    // row order among equals).
    let first = session
        .per_request
        .iter()
        .filter(|r| r.agent.is_empty())
        .min_by(|a, b| match (&a.at, &b.at) {
            (Some(x), Some(y)) => x.cmp(y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        })?;
    let observed = first.observed;
    let from_capture = captured
        .iter()
        .filter(|c| {
            (!c.session.is_empty() && c.session == session.session)
                || (!c.native_session.is_empty() && c.native_session == session.native_session)
        })
        .flat_map(|c| &c.requests)
        // Captures are in time order (file stems): the earliest one reporting
        // the observed input. Two requests with the same count cannot be told
        // apart by it; the earlier one wins.
        .find(|r| r.reported.0 == Some(observed))
        .map(|r| r.classes);
    let mut classes = Vec::new();
    let mut add = |class, estimate: Estimate, source| {
        if let Some(tokens) = estimate.0 {
            classes.push(ClassShare {
                class,
                tokens,
                source,
            });
        }
    };
    let capture = from_capture.unwrap_or_default();
    add(
        Class::NativeToolSchema,
        capture.native_tool_schema,
        "capture",
    );
    add(Class::McpToolSchema, capture.mcp_tool_schema, "capture");
    let hook = if capture.hook_output.0.is_some() {
        (capture.hook_output, "capture")
    } else {
        (
            transcript_hooks(session, first.model.as_deref(), roots),
            "transcript",
        )
    };
    add(Class::HookOutput, hook.0, hook.1);
    if classes.is_empty() {
        return None;
    }
    let low: u64 = classes.iter().map(|c| c.tokens.min).sum();
    let high: u64 = classes.iter().map(|c| c.tokens.max).sum();
    Some(FirstRequest {
        observed,
        classes,
        harness_system: Range {
            min: observed.saturating_sub(high),
            max: observed.saturating_sub(low),
        },
    })
}

/// The hook output the transcript shows before the first request, estimated.
/// Without a transcript, a model or any hook output it is unknown.
fn transcript_hooks(session: &Session, model: Option<&str>, roots: &Roots) -> Estimate {
    let Some(model) = model else {
        return Estimate(None);
    };
    if session.harness != "claude-code" {
        return Estimate(None);
    }
    let Some(main) = usage::claude_logs(roots, &session.native_session)
        .into_iter()
        .next()
    else {
        return Estimate(None);
    };
    let Ok(file) = File::open(&main) else {
        return Estimate(None);
    };
    let text = providers::usage::hook_output_before_first_request(
        Harness::ClaudeCode,
        BufReader::new(file).lines(),
    );
    if text.is_empty() {
        return Estimate(None);
    }
    let tokens = tokenize::estimate(model, &text);
    Estimate(Some(Range {
        min: tokens.min,
        max: tokens.max,
    }))
}

pub(super) fn write_human(
    split: &FirstRequest,
    w: &mut impl std::io::Write,
) -> std::io::Result<()> {
    let parts: Vec<String> = split
        .classes
        .iter()
        .map(|c| {
            format!(
                "{} {}-{} ({})",
                c.class.label(),
                c.tokens.min,
                c.tokens.max,
                c.source
            )
        })
        .collect();
    writeln!(
        w,
        "  first request classes: {}; harness system prompt {}-{} (the remainder)",
        parts.join(", "),
        split.harness_system.min,
        split.harness_system.max
    )
}
