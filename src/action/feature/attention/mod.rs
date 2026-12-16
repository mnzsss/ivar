//! `ivar feature status <feature> --attention` — what keeps a feature from
//! moving on, who must act, the next action and how old the evidence is.
//!
//! This only reads. It writes no record, spool, comment or pull request, and
//! it activates nothing from the contract suggestions.
//!
//! # Order
//!
//! Confirmed failure (run, CI, integration) > a pending human decision >
//! work or CI in flight > missing information > local review pending >
//! review the preview. Ties break by depth, feature, repo, then code.
//!
//! # Honesty
//!
//! A source that cannot answer (GitHub down, memory spooled, run unreadable)
//! becomes an `unknown` item, never `clear`. `clear` only suggests a delivery
//! preview; it never authorises a delivery.

mod contracts;
mod local;
mod memory;
mod pull_request;
mod sink;

use serde::Serialize;

use self::contracts::contract_suggestions;
use self::local::{comment_items, gate_items, integration_items, run_items};
use self::memory::memory_items;
use self::pull_request::pull_request_items;
use self::sink::{Finding, Sink};
use super::relations;
use crate::domain::name::{FeatureName, RepoName};
use crate::error::Failure;
use crate::git::Git;
use crate::infra::clock::now_epoch_secs;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

/// Where an item stands. Declaration order is the priority order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionState {
    /// Something confirmed failed.
    Failed,
    /// A human decision is pending.
    NeedsHuman,
    /// Work or CI is in flight.
    Running,
    /// A source could not answer.
    Unknown,
    /// A local review is pending.
    Review,
    /// Nothing blocks: review the delivery preview.
    Clear,
}

/// Who must act next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AttentionOwner {
    /// The coordinator driving the feature.
    Coordinator,
    /// A human decision.
    Human,
    /// CI, which is running or reporting.
    Ci,
    /// A reviewer.
    Reviewer,
    /// Nobody can be named: the evidence is missing.
    Unknown,
}

/// One thing that keeps a feature from moving on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AttentionItem {
    /// Stable code, `attention.<what>`.
    pub code: String,
    /// Where the item stands.
    pub state: AttentionState,
    /// Who must act.
    pub owner: AttentionOwner,
    /// The next action, a command or a sentence.
    pub next_action: String,
    /// The feature the item is about.
    pub feature: FeatureName,
    /// The repo, when the item is about one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<RepoName>,
    /// When the evidence was recorded or observed, RFC 3339 UTC.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<String>,
    /// Age of the evidence in seconds when it was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub age_seconds: Option<u64>,
}

/// A repo pair the graph links, as a candidate for a contract. Nothing is
/// activated from it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ContractSuggestion {
    /// The repo that depends on the other.
    pub from: RepoName,
    /// The repo depended on.
    pub to: RepoName,
    /// The edge kind the graph recorded.
    pub kind: String,
    /// The highest confidence among the pair's edges.
    pub confidence: f64,
    /// How many edges link the pair.
    pub edges: u64,
}

/// What `--attention` found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Attention {
    /// The first item: the action to take now. `None` only when nothing could
    /// be said at all.
    pub primary: Option<AttentionItem>,
    /// Every item, ordered as described in the module docs; the primary first.
    pub items: Vec<AttentionItem>,
    /// Cross-repo contract candidates from the graph.
    pub suggestions: Vec<ContractSuggestion>,
}

impl Attention {
    /// The one-sentence reason a code stands for.
    #[must_use]
    pub fn reason(code: &str) -> &'static str {
        match code {
            "attention.gate_pending" => "an approval gate is not approved",
            "attention.run_failed" => "the last run failed or contradicts itself",
            "attention.run_active" => "a run is in progress",
            "attention.run_blocked" => "a run waits for a human decision",
            "attention.run_stale" => "the last run is not proof for the current plan or heads",
            "attention.run_unreadable" => "the run history cannot be read",
            "attention.integration_failed" => "the integration evidence failed",
            "attention.integration_stale" => "the integration evidence no longer matches git",
            "attention.comments_open" => "local review comments are still open",
            "attention.ci_failing" => "required CI checks fail on the pull request head",
            "attention.ci_pending" => "required CI checks are still running",
            "attention.ci_passing" => "required CI checks pass on the pull request head",
            "attention.ci_absent" => "the pull request reports no required checks",
            "attention.ci_unreadable" => "CI could not be read",
            "attention.pr_head_changed" => "the pull request head is not the local branch tip",
            "attention.pr_unknown" => "the pull request could not be observed",
            "attention.pr_expected_unknown" => {
                "the head the pull request should have could not be computed locally"
            }
            "attention.memory_unreviewed" => "no consolidated memory review exists",
            "attention.memory_outdated" => "the branch moved since the memory review",
            "attention.memory_pending" => "the capture spool holds records not yet consolidated",
            "attention.memory_unreadable" => "memory could not be read",
            "attention.feature_unreadable" => "the feature record cannot be read",
            "attention.gate_unreadable" => "the approval record cannot be read",
            "attention.comments_unreadable" => "the review comments cannot be read",
            "attention.clear" => "nothing blocks the feature",
            _ => "see the next action",
        }
    }

    /// Write the human rendering: the main action, its owner and reason, then
    /// the secondary items and any contract suggestions.
    ///
    /// # Errors
    ///
    /// When the writer fails.
    pub fn write_human(&self, w: &mut impl std::io::Write) -> std::io::Result<()> {
        writeln!(w, "Attention:")?;
        let Some(primary) = &self.primary else {
            writeln!(w, "  nothing to report")?;
            return Ok(());
        };
        writeln!(w, "  next: {}", primary.next_action)?;
        writeln!(
            w,
            "  owner: {}; because {} ({})",
            owner_word(primary.owner),
            Self::reason(&primary.code),
            line_subject(primary)
        )?;
        let rest = self.items.iter().skip(1).collect::<Vec<_>>();
        if !rest.is_empty() {
            writeln!(w, "  also:")?;
            for item in rest {
                writeln!(
                    w,
                    "    [{}] {} - {}: {} (owner: {}{})",
                    state_word(item.state),
                    line_subject(item),
                    Self::reason(&item.code),
                    item.next_action,
                    owner_word(item.owner),
                    age_word(item),
                )?;
            }
        }
        if !self.suggestions.is_empty() {
            writeln!(w, "  contract candidates (graph, not active):")?;
            for s in &self.suggestions {
                writeln!(
                    w,
                    "    {} -> {} ({}, confidence {:.2}, {} edge(s))",
                    s.from, s.to, s.kind, s.confidence, s.edges
                )?;
            }
        }
        Ok(())
    }
}

fn line_subject(item: &AttentionItem) -> String {
    match &item.repo {
        Some(repo) => format!("{}/{repo}, {}", item.feature, item.code),
        None => format!("{}, {}", item.feature, item.code),
    }
}

fn age_word(item: &AttentionItem) -> String {
    item.age_seconds
        .map_or_else(String::new, |secs| format!(", evidence {secs}s old"))
}

fn owner_word(owner: AttentionOwner) -> &'static str {
    match owner {
        AttentionOwner::Coordinator => "coordinator",
        AttentionOwner::Human => "human",
        AttentionOwner::Ci => "ci",
        AttentionOwner::Reviewer => "reviewer",
        AttentionOwner::Unknown => "unknown",
    }
}

fn state_word(state: AttentionState) -> &'static str {
    match state {
        AttentionState::Failed => "failed",
        AttentionState::NeedsHuman => "needs_human",
        AttentionState::Running => "running",
        AttentionState::Unknown => "unknown",
        AttentionState::Review => "review",
        AttentionState::Clear => "clear",
    }
}

/// Gather what blocks `root` and its subtree.
///
/// Every recorded pull request in the subtree is read from GitHub (head and
/// required checks); only an open one yields CI items, and one that cannot be
/// read is reported `unknown`.
pub(crate) fn attention(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    root: &FeatureName,
) -> Result<Attention, Failure> {
    attention_at(git, layout, manifest, root, now_epoch_secs())
}

fn attention_at(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    root: &FeatureName,
    now: i64,
) -> Result<Attention, Failure> {
    let tree = relations::subtree_status(git, layout, manifest, root)?;
    let mut sink = Sink {
        now,
        items: Vec::new(),
    };
    let mut root_feature = None;
    for entry in &tree {
        gate_items(layout, entry, &mut sink);
        integration_items(entry, &mut sink);
        comment_items(layout, entry, &mut sink);
        match relations::read_feature(layout, &entry.feature) {
            Ok(feature) => {
                run_items(git, layout, entry, &feature, &mut sink);
                pull_request_items(git, layout, manifest, &feature, entry.depth, &mut sink);
                if entry.feature == *root {
                    root_feature = Some(feature);
                }
            }
            Err(_) => sink.push(
                entry.depth,
                Finding::new(
                    (
                        "attention.feature_unreadable",
                        AttentionState::Unknown,
                        AttentionOwner::Unknown,
                        "repair the feature record: ivar doctor".to_owned(),
                    ),
                    &entry.feature,
                ),
            ),
        }
    }
    if let Some(feature) = root_feature
        .as_ref()
        .filter(|feature| feature.parent.is_none())
    {
        memory_items(layout, root, feature, &mut sink);
    }

    if sink
        .items
        .iter()
        .all(|r| r.item.state == AttentionState::Clear)
    {
        sink.push(
            0,
            Finding::new(
                (
                    "attention.clear",
                    AttentionState::Clear,
                    AttentionOwner::Reviewer,
                    format!("ivar feature deliver {root} --preview"),
                ),
                root,
            ),
        );
    }
    sink.items.sort_by(|a, b| {
        (
            a.item.state,
            a.depth,
            &a.item.feature,
            &a.item.repo,
            &a.item.code,
        )
            .cmp(&(
                b.item.state,
                b.depth,
                &b.item.feature,
                &b.item.repo,
                &b.item.code,
            ))
    });
    let items: Vec<AttentionItem> = sink.items.into_iter().map(|r| r.item).collect();
    Ok(Attention {
        primary: items.first().cloned(),
        suggestions: root_feature
            .as_ref()
            .map_or_else(Vec::new, |feature| contract_suggestions(layout, feature)),
        items,
    })
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/feature/attention.rs"]
mod tests;
