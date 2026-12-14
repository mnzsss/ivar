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
use crate::domain::context::proposal::Proposal;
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
    /// Why there is no analysis when `unavailable`, or else what a run that
    /// happened could not save.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// How many sources were sent, or would have been.
    pub sources: usize,
    /// Sources a finding can be about that were analysed at their current text.
    pub covered: usize,
    /// How many such sources the hall has.
    pub total: usize,
    /// Candidate sources of this run too long for one prompt, so only the
    /// start of each was sent. Zero when `cached`.
    #[serde(skip_serializing_if = "is_zero")]
    pub clipped: usize,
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
            covered: 0,
            total: 0,
            clipped: 0,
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
        if let (State::Unavailable, Some(reason)) = (self.state, &self.reason) {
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
        let part = match self.clipped {
            0 => String::new(),
            n => format!(" ({n} only in part: too long for one prompt)"),
        };
        if self.total > self.covered {
            writeln!(
                w,
                "  Covered {} of {} canonical sources{part}; run again to cover the remaining {}.",
                self.covered,
                self.total,
                self.total - self.covered
            )?;
        } else if self.total > 0 {
            writeln!(w, "  Covered all {} canonical sources{part}.", self.total)?;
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
        if let Some(reason) = &self.reason {
            writeln!(w, "  {reason}")?;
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
    let (skill, version) = sources::skill();
    // What another version of the skill read or found does not count.
    let previous = context_semantic::read(layout)
        .and_then(Cache::current)
        .filter(|cache| cache.skill_version == version);
    let mut covered = previous
        .as_ref()
        .map(|cache| cache.covered.clone())
        .unwrap_or_default();
    let gathered = match sources::gather(ctx, layout, &covered) {
        Ok(gathered) => gathered,
        Err(why) => return Analysis::unavailable(why),
    };
    let (mut done, total) = semantic::coverage(&covered, &gathered.all);
    let status = |state, covered, dropped, proposals| Status {
        state,
        reason: None,
        sources: gathered.known.len(),
        covered,
        total,
        clipped: 0,
        omitted: gathered.omitted,
        dropped,
        proposals,
    };
    if gathered.known.is_empty() {
        return Analysis {
            findings: Vec::new(),
            status: status(State::Ran, done, 0, Vec::new()),
        };
    }
    let key = semantic::cache_key(&gathered.all, &version);
    if done == total
        && let Some(accepted) = previous
            .as_ref()
            .and_then(|cache| cache.reuse(&key, &gathered.all))
    {
        return Analysis {
            findings: findings_of(&accepted, &gathered.all),
            status: status(State::Cached, done, 0, Vec::new()),
        };
    }
    let (prompt, clipped) = sources::prompt(skill, &gathered.sent);
    let output = match run(layout, tool, env, &prompt) {
        Ok(output) => output,
        Err(why) => return Analysis::unavailable(why),
    };
    let response = match semantic::parse(&output) {
        Ok(response) => response,
        Err(malformed) => return Analysis::unavailable(malformed.to_string()),
    };
    let checked = semantic::validate(response, &gathered.known, &rfc3339_now());
    // What earlier runs found and this one did not look at again.
    let mut accepted = previous
        .as_ref()
        .map(|cache| cache.carried(&gathered.all, &gathered.known))
        .unwrap_or_default();
    accepted.extend(checked.findings);
    accepted.sort_by(|a, b| (a.code, &a.source_ids).cmp(&(b.code, &b.source_ids)));
    // A saved proposal stays under the same rule as a finding.
    let keep = |p: &Proposal| {
        let ids: Vec<&String> = [&p.origin.source, &p.destination.source]
            .into_iter()
            .flatten()
            .collect();
        semantic::outlives(&ids, &covered, &gathered.all, &gathered.known)
    };
    // What cannot be saved costs the next run a repeat: the findings are still
    // reported, coverage stays what is on disk and the status says why.
    let mut reason = None;
    let mut proposals = Vec::new();
    match context_proposals::replace_semantic(layout, &checked.proposals, &keep) {
        // Proposals that were not saved leave the batch uncovered and
        // uncached, so the next run asks about it again.
        Err(why) => reason = Some(format!("proposals could not be saved: {}", why.what)),
        Ok(()) => {
            proposals = checked.proposals.iter().map(|p| p.id.clone()).collect();
            covered.retain(|id, hash| gathered.all.get(id).is_some_and(|k| k.hash == *hash));
            covered.extend(
                gathered
                    .known
                    .iter()
                    .map(|(id, known)| (id.clone(), known.hash.clone())),
            );
            let now = semantic::coverage(&covered, &gathered.all).0;
            let mut cache = Cache::of(&key, &accepted);
            cache.covered = covered;
            cache.skill_version = version;
            match context_semantic::write(layout, &cache) {
                Ok(()) => done = now,
                Err(why) => reason = Some(format!("coverage could not be saved: {}", why.what)),
            }
        }
    }
    Analysis {
        findings: findings_of(&accepted, &gathered.all),
        status: Status {
            reason,
            clipped,
            ..status(State::Ran, done, checked.dropped, proposals)
        },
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
