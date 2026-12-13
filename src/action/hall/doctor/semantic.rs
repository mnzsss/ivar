//! `ivar doctor --semantic`: findings that need judgement, raised by the
//! user's own agent and never stated as fact.
//!
//! The agent runs through [`run_spec`], as `ivar agent run` does, with the
//! `ivar-context` skill and the canonical sources named in
//! [`super::semantic_sources`]. It cannot write anything. Its answer is
//! untrusted: [`validate`] keeps only findings about sources that were sent,
//! each with a confidence, and no finding is above a warning. Proposals it
//! returns are saved in the one proposal format of `ivar context optimize`,
//! with `layer: "semantic"`; nothing is applied.
//!
//! Nothing here fails the diagnosis. A missing provider, a timeout, an agent
//! failure or a response that is not valid ends in
//! `semantic analysis unavailable: <reason>`, which is never a clean result
//! and never changes the exit code.

use std::collections::BTreeMap;
use std::io;
use std::time::Duration;

use serde::Serialize;

use crate::action::Ctx;
use crate::action::agent::run::{HostDeps, run_spec};
use crate::domain::agent::receipt::{AgentRunOutcome, Trigger};
use crate::domain::agent::spec::{AgentFrontmatter, AgentSpec, Runtime};
use crate::domain::context::semantic::{self, Accepted, Cache, Known};
use crate::domain::finding::{Evidence, EvidenceMethod, Finding};
use crate::domain::session::rfc3339_now;
use crate::error::Failure;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::{context_proposals, context_semantic};

use super::super::resolver::tool_for;
use super::semantic_sources as sources;

/// The agent's name: its receipts are filed under it.
const AGENT: &str = "ivar-context";

/// How long one run may take.
const TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// The machine the agent runs on, which tests replace.
pub(crate) struct Env<'a> {
    pub host: &'a dyn Fn() -> Result<HostDeps, Failure>,
    pub timeout: Duration,
}

impl Env<'static> {
    pub(crate) fn system() -> Self {
        Self {
            host: &HostDeps::system,
            timeout: TIMEOUT,
        }
    }
}

/// How a `--semantic` run ended. Left out of the JSON when `--semantic` was
/// not asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Ran,
    Cached,
    Unavailable,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    /// `ran`, `cached` (the findings of an earlier run on the same source
    /// hashes, with no agent call) or `unavailable`.
    pub state: State,
    /// Why there is no analysis. Only when `unavailable`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// How many sources were sent, or would have been.
    pub sources: usize,
    /// Sources left out for being more than one run sends.
    #[serde(skip_serializing_if = "is_zero")]
    pub omitted: usize,
    /// Findings and proposals of the response that failed a check.
    #[serde(skip_serializing_if = "is_zero")]
    pub dropped: usize,
    /// The ids of the proposals saved, for `ivar context optimize --apply`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub proposals: Vec<String>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl Status {
    fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            state: State::Unavailable,
            reason: Some(reason.into()),
            sources: 0,
            omitted: 0,
            dropped: 0,
            proposals: Vec::new(),
        }
    }

    /// Whether the semantic codes were evaluated this time.
    #[must_use]
    pub fn evaluated(&self) -> bool {
        self.state != State::Unavailable
    }

    #[must_use]
    pub fn cached(&self) -> bool {
        self.state == State::Cached
    }

    pub(super) fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        if let Some(reason) = &self.reason {
            return writeln!(w, "semantic analysis unavailable: {reason}");
        }
        let origin = if self.cached() {
            "reused from an earlier run on unchanged sources"
        } else {
            "run by your agent"
        };
        writeln!(
            w,
            "Semantic analysis of {} sources, {origin}. Its findings are hypotheses, not facts; nothing was changed.",
            self.sources
        )?;
        if self.omitted > 0 {
            writeln!(
                w,
                "  {} more sources were left out: one run sends at most 40.",
                self.omitted
            )?;
        }
        if self.dropped > 0 {
            writeln!(
                w,
                "  {} findings or proposals of the response failed a check and were dropped.",
                self.dropped
            )?;
        }
        if !self.proposals.is_empty() {
            writeln!(
                w,
                "  Proposals saved: {}. Review and apply with `ivar context optimize --apply <id>`.",
                self.proposals.join(", ")
            )?;
        }
        Ok(())
    }
}

pub(super) struct Analysis {
    pub findings: Vec<Finding>,
    pub status: Status,
}

impl Analysis {
    fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            findings: Vec::new(),
            status: Status::unavailable(reason),
        }
    }
}

/// Ask the agent about the hall's canonical sources, or reuse what an
/// earlier run found on the same hashes.
pub(super) fn analyse(ctx: &Ctx, layout: &Layout, manifest: &Manifest, env: &Env<'_>) -> Analysis {
    // Nothing is read or sent before there is an agent to send it to.
    let Some(tool) = tool_for(manifest) else {
        return Analysis::unavailable(
            "none of the hall's providers has an agent tool to run it with",
        );
    };
    let gathered = match sources::gather(ctx, layout) {
        Ok(gathered) => gathered,
        Err(why) => return Analysis::unavailable(why),
    };
    let status = |state, dropped, proposals| Status {
        state,
        reason: None,
        sources: gathered.known.len(),
        omitted: gathered.omitted,
        dropped,
        proposals,
    };
    if gathered.known.is_empty() {
        return Analysis {
            findings: Vec::new(),
            status: status(State::Ran, 0, Vec::new()),
        };
    }
    let (skill, version) = sources::skill();
    let key = semantic::cache_key(&gathered.known, &version);
    if let Some(accepted) =
        context_semantic::read(layout).and_then(|cache| cache.reuse(&key, &gathered.known))
    {
        return Analysis {
            findings: findings_of(&accepted, &gathered.known),
            status: status(State::Cached, 0, Vec::new()),
        };
    }
    let prompt = sources::prompt(skill, &gathered.sent);
    let output = match run(layout, tool, env, &prompt) {
        Ok(output) => output,
        Err(why) => return Analysis::unavailable(why),
    };
    let response = match semantic::parse(&output) {
        Ok(response) => response,
        Err(malformed) => return Analysis::unavailable(malformed.to_string()),
    };
    let checked = semantic::validate(response, &gathered.known, &rfc3339_now());
    // Best effort: a cache or a proposal that cannot be written costs the
    // next run a repeat, and the findings are still reported.
    let _ = context_semantic::write(layout, &Cache::of(&key, &checked.findings));
    let saved = context_proposals::replace_semantic(layout, &checked.proposals).is_ok();
    let proposals = if saved {
        checked.proposals.iter().map(|p| p.id.clone()).collect()
    } else {
        Vec::new()
    };
    Analysis {
        findings: findings_of(&checked.findings, &gathered.known),
        status: status(State::Ran, checked.dropped, proposals),
    }
}

/// Run the agent on `prompt` and return its final message.
fn run(
    layout: &Layout,
    tool: crate::domain::agent::tool::Tool,
    env: &Env<'_>,
    prompt: &str,
) -> Result<String, String> {
    let frontmatter = AgentFrontmatter {
        // A spec needs a timing; this one is never scheduled.
        schedule: Some("@daily".to_owned()),
        runtime: Runtime::Host,
        tool: Some(tool.as_str().to_owned()),
        ..AgentFrontmatter::default()
    };
    let mut spec = AgentSpec::from_parts(AGENT, frontmatter, prompt)
        .map_err(|e| format!("the {AGENT} spec is invalid: `{}`: {}", e.field, e.reason))?;
    spec.timeout = env.timeout;
    let report = run_spec(
        &Ctx::new(layout.root()),
        layout,
        &spec,
        Trigger::Manual,
        env.host,
        &|_| true,
    )
    .map_err(|failure| format!("{AGENT} could not run: {}", failure.what))?;
    let receipt = report.value;
    match receipt.outcome {
        AgentRunOutcome::Succeeded => Ok(receipt.output),
        AgentRunOutcome::TimedOut => Err(format!(
            "{AGENT} did not finish within {}s",
            env.timeout.as_secs()
        )),
        other => Err(format!("{AGENT} {}", other.as_str())),
    }
}

/// The findings of `accepted`. Every one is a warning at most, carries its
/// confidence and cites source ids only.
fn findings_of(accepted: &[Accepted], known: &BTreeMap<String, Known>) -> Vec<Finding> {
    accepted
        .iter()
        .map(|found| {
            let ids = &found.source_ids;
            let first = ids.first().map_or("", String::as_str);
            let second = ids.get(1).map_or("", String::as_str);
            let (message, fix) = match found.code {
                "context.conflict" => (
                    format!(
                        "{first} and {second} may contradict each other, so an agent can follow either; the conflict is unresolved and ivar changes nothing"
                    ),
                    "Decide which source holds and edit the other yourself.",
                ),
                "context.stale_semantic" => (
                    format!(
                        "{first} may be superseded by {second}, so an agent can act on a decision that no longer holds; the page stays as history"
                    ),
                    "If you agree, record the newer decision; the old page is not deleted.",
                ),
                _ => (
                    format!(
                        "{first} may apply more widely than it should, so it can load or steer work it was not written for"
                    ),
                    "If you agree, narrow its scope or move the general part elsewhere.",
                ),
            };
            let fix = if found.action.is_empty() {
                fix.to_owned()
            } else {
                found.action.clone()
            };
            let policy = ids.iter().any(|id| known.get(id).is_some_and(|k| k.policy));
            let finding = Finding::new(found.code, ids.join(","), message, fix)
                .with_confidence(found.confidence)
                .with_command("ivar doctor --semantic")
                .with_evidence(Evidence::new(
                    EvidenceMethod::Unknown,
                    [("sources", ids.len() as u64)],
                    ids.clone(),
                ));
            // A finding that cites policy is never silenced.
            if policy { finding } else { finding.suppressible() }
        })
        .collect()
}
