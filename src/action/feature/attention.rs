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

use std::collections::BTreeSet;
use std::fmt::Write as _;

use camino::Utf8Path;
use serde::Serialize;

use super::deliver::repos::build_repos;
use super::deliver::run_gate::evaluate_run;
use super::pull_requests::{observe_pull_request, required_checks};
use super::relations::{self, TreeEntry};
use crate::action::memory::review::{feature_heads, review_read_only_in};
use crate::action::memory::status::SpoolStatus;
use crate::action::plan::identity::PlanIdentity;
use crate::domain::feature::{
    ApprovalState, DeliveryAction, DeliveryMode, DeliveryRepo, Feature, FeatureIntegrationState,
    Gate, GateState, RunGate, RunStatus,
};
use crate::domain::name::{FeatureName, RepoName};
use crate::domain::session::{epoch_secs_from_rfc3339, rfc3339_from_epoch_secs};
use crate::error::Failure;
use crate::git::Git;
use crate::infra::clock::now_epoch_secs;
use crate::store::feature::run::history;
use crate::store::graph::db::GraphDb;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::review::{CommentStatus, ReviewComments};

/// How many contract suggestions are reported at most.
const MAX_SUGGESTIONS: usize = 10;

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
            "attention.memory_unreviewed" => "no consolidated memory review exists",
            "attention.memory_outdated" => "the branch moved since the memory review",
            "attention.memory_pending" => "the capture spool holds records not yet consolidated",
            "attention.memory_unreadable" => "memory could not be read",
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

/// An item with the sort keys the output does not carry.
struct Ranked {
    depth: usize,
    item: AttentionItem,
}

struct Sink {
    now: i64,
    items: Vec<Ranked>,
}

impl Sink {
    #[allow(clippy::too_many_arguments)]
    fn push(
        &mut self,
        depth: usize,
        code: &str,
        state: AttentionState,
        owner: AttentionOwner,
        next_action: String,
        feature: &FeatureName,
        repo: Option<&RepoName>,
        observed_at: Option<&str>,
    ) {
        let age_seconds = observed_at
            .and_then(epoch_secs_from_rfc3339)
            .map(|at| u64::try_from((self.now - at).max(0)).unwrap_or(0));
        self.items.push(Ranked {
            depth,
            item: AttentionItem {
                code: code.to_owned(),
                state,
                owner,
                next_action,
                feature: feature.clone(),
                repo: repo.cloned(),
                observed_at: observed_at.map(str::to_owned),
                age_seconds,
            },
        });
    }
}

/// Gather what blocks `root` and its subtree.
///
/// `live_pr` allows the reads of GitHub (pull request head and required
/// checks) for a promotion with an open recorded pull request; without it
/// such a promotion is reported `unknown`.
pub(crate) fn attention(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    root: &FeatureName,
    live_pr: bool,
) -> Result<Attention, Failure> {
    attention_at(git, layout, manifest, root, live_pr, now_epoch_secs())
}

fn attention_at(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    root: &FeatureName,
    live_pr: bool,
    now: i64,
) -> Result<Attention, Failure> {
    let tree = relations::subtree_status(git, layout, manifest, root)?;
    let mut sink = Sink {
        now,
        items: Vec::new(),
    };
    for entry in &tree {
        let feature = relations::read_feature(layout, &entry.feature)?;
        gate_items(layout, entry, &mut sink)?;
        run_items(git, layout, entry, &feature, &mut sink);
        integration_items(entry, &mut sink);
        comment_items(layout, entry, &mut sink)?;
    }
    let root_feature = relations::read_feature(layout, root)?;
    if root_feature.parent.is_none() {
        memory_items(layout, root, &root_feature, &mut sink);
        pull_request_items(git, layout, manifest, &root_feature, live_pr, &mut sink);
    }

    if sink
        .items
        .iter()
        .all(|r| r.item.state == AttentionState::Clear)
    {
        sink.push(
            0,
            "attention.clear",
            AttentionState::Clear,
            AttentionOwner::Reviewer,
            format!("ivar feature deliver {root} --preview"),
            root,
            None,
            None,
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
        suggestions: contract_suggestions(layout, &root_feature),
        items,
    })
}

/// The first gate (upstream first) that is not approved.
fn gate_items(layout: &Layout, entry: &TreeEntry, sink: &mut Sink) -> Result<(), Failure> {
    let approvals = ApprovalState::read(layout, &entry.feature)?;
    for gate in Gate::ALL {
        let state = approvals
            .as_ref()
            .and_then(|a| a.state(gate))
            .unwrap_or(GateState::Pending);
        if state != GateState::Approved {
            let observed = approvals
                .as_ref()
                .and_then(|a| a.record(gate))
                .and_then(|record| serde_json::to_value(record).ok())
                .and_then(|v| {
                    v.get("approved_at")
                        .or_else(|| v.get("updated_at"))
                        .and_then(|t| t.as_str().map(str::to_owned))
                });
            sink.push(
                entry.depth,
                "attention.gate_pending",
                AttentionState::NeedsHuman,
                AttentionOwner::Human,
                format!(
                    "review the {gate} and approve it: ivar plan approve {} {gate}",
                    entry.feature
                ),
                &entry.feature,
                None,
                observed.as_deref(),
            );
            break;
        }
    }
    Ok(())
}

/// The run of one feature, judged by the delivery run gate.
fn run_items(
    git: &impl Git,
    layout: &Layout,
    entry: &TreeEntry,
    feature: &Feature,
    sink: &mut Sink,
) {
    let plan_identity = PlanIdentity::read(&layout.plan_dir(&entry.feature).join("plan.md"))
        .ok()
        .flatten()
        .map(|identity| identity.fingerprint);
    let probes: Vec<DeliveryRepo> = feature
        .promotions
        .keys()
        .map(|repo| head_probe(git, layout, feature, repo))
        .collect();
    let run = evaluate_run(layout, &entry.feature, plan_identity.as_deref(), &probes);
    let observed = history(layout, &entry.feature)
        .ok()
        .and_then(|receipts| receipts.first().map(|r| r.updated_at.clone()));
    let feature_name = &entry.feature;
    let (code, state, owner, next) = match run.gate {
        RunGate::Absent | RunGate::Coherent => return,
        RunGate::Active => match entry.run.as_ref().map(|r| r.status) {
            Some(RunStatus::Blocked | RunStatus::Diverged) => (
                "attention.run_blocked",
                AttentionState::NeedsHuman,
                AttentionOwner::Human,
                format!(
                    "decide what the run needs, then continue it: ivar feature execute status {feature_name}"
                ),
            ),
            _ => (
                "attention.run_active",
                AttentionState::Running,
                AttentionOwner::Coordinator,
                format!(
                    "wait for the run, then finish it: ivar feature execute status {feature_name}"
                ),
            ),
        },
        RunGate::Failed => (
            "attention.run_failed",
            AttentionState::Failed,
            AttentionOwner::Coordinator,
            format!(
                "fix the cause, then start a new run: ivar feature execute start {feature_name}"
            ),
        ),
        RunGate::Stale => (
            "attention.run_stale",
            AttentionState::Review,
            AttentionOwner::Coordinator,
            format!(
                "run again for the current plan and heads: ivar feature execute start {feature_name}"
            ),
        ),
        RunGate::Unreadable => (
            "attention.run_unreadable",
            AttentionState::Unknown,
            AttentionOwner::Unknown,
            format!("repair the run record of `{feature_name}`: ivar doctor"),
        ),
    };
    sink.push(
        entry.depth,
        code,
        state,
        owner,
        next,
        feature_name,
        None,
        observed.as_deref(),
    );
}

/// Only `run_gate` reads the repo and head of a probe, so every other field is
/// the most inert value.
fn head_probe(git: &impl Git, layout: &Layout, feature: &Feature, repo: &RepoName) -> DeliveryRepo {
    DeliveryRepo {
        repo: repo.clone(),
        local_branch: feature.branch.clone(),
        source_sha: git
            .revision_commit(&layout.repo_bare(repo), feature.branch.as_str())
            .ok(),
        checks_fingerprint: String::new(),
        remote: String::new(),
        ref_prefix: None,
        push_refspec: String::new(),
        action: DeliveryAction::PushOnly,
        base_branch: feature.branch.clone(),
        dependencies: Vec::new(),
        blockers: Vec::new(),
        pending: Vec::new(),
        pr_url: None,
        default_branch: None,
        ff_possible: None,
        remote_default_tip: None,
        replaces_remote_tip: None,
        pr_title: None,
        pr_body: None,
        draft: None,
        merged_pr: None,
    }
}

/// A child's integration evidence. A root never has receipts to judge.
fn integration_items(entry: &TreeEntry, sink: &mut Sink) {
    if entry.parent.is_none() {
        return;
    }
    let (code, state, owner, next) = match entry.state {
        FeatureIntegrationState::Failed => (
            "attention.integration_failed",
            AttentionState::Failed,
            AttentionOwner::Coordinator,
            format!(
                "fix the failing checks, then: ivar feature integrate {}",
                entry.feature
            ),
        ),
        FeatureIntegrationState::Stale => (
            "attention.integration_stale",
            AttentionState::NeedsHuman,
            AttentionOwner::Human,
            format!(
                "decide how to restore or redo the integration: ivar feature integrate {}",
                entry.feature
            ),
        ),
        _ => return,
    };
    sink.push(
        entry.depth,
        code,
        state,
        owner,
        next,
        &entry.feature,
        None,
        None,
    );
}

/// Open comments, counted only; no body is read into the output.
fn comment_items(layout: &Layout, entry: &TreeEntry, sink: &mut Sink) -> Result<(), Failure> {
    let open = ReviewComments::read(layout, &entry.feature)?
        .comments
        .iter()
        .filter(|c| c.status == CommentStatus::Open)
        .count();
    if open > 0 {
        sink.push(
            entry.depth,
            "attention.comments_open",
            AttentionState::Review,
            AttentionOwner::Coordinator,
            format!(
                "resolve {open} open comment(s): ivar review comment list {} --status open",
                entry.feature
            ),
            &entry.feature,
            None,
            None,
        );
    }
    Ok(())
}

/// Memory, read without draining: only consolidated records count.
fn memory_items(layout: &Layout, root: &FeatureName, feature: &Feature, sink: &mut Sink) {
    let review_cmd = format!("ivar memory review {root} --confirm");
    if SpoolStatus::read(&layout.memory_spool_dir()).files > 0 {
        sink.push(
            0,
            "attention.memory_pending",
            AttentionState::Unknown,
            AttentionOwner::Unknown,
            "drain the capture spool, then read again: ivar memory status".to_owned(),
            root,
            None,
            None,
        );
        return;
    }
    if !layout.memory_db().exists() {
        sink.push(
            0,
            "attention.memory_unreviewed",
            AttentionState::Review,
            AttentionOwner::Coordinator,
            review_cmd,
            root,
            None,
            None,
        );
        return;
    }
    match review_read_only_in(layout, root) {
        Err(_) => sink.push(
            0,
            "attention.memory_unreadable",
            AttentionState::Unknown,
            AttentionOwner::Unknown,
            "repair memory: ivar doctor".to_owned(),
            root,
            None,
            None,
        ),
        Ok(report) => match &report.value.last {
            None => sink.push(
                0,
                "attention.memory_unreviewed",
                AttentionState::Review,
                AttentionOwner::Coordinator,
                review_cmd,
                root,
                None,
                None,
            ),
            Some(last) => {
                let current = feature_heads(layout, feature);
                let moved = current
                    .iter()
                    .any(|(repo, head)| last.heads.get(repo).is_some_and(|then| then != head));
                if moved {
                    sink.push(
                        0,
                        "attention.memory_outdated",
                        AttentionState::Review,
                        AttentionOwner::Coordinator,
                        review_cmd,
                        root,
                        None,
                        Some(&last.occurred_at),
                    );
                }
            }
        },
    }
}

/// Open recorded pull requests: head first, CI only for the expected head.
fn pull_request_items(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
    live_pr: bool,
    sink: &mut Sink,
) {
    let root = &feature.name;
    for (repo, promotion) in &feature.promotions {
        let Some(url) = &promotion.pr_url else {
            continue;
        };
        let unknown = |sink: &mut Sink, code: &str, owner| {
            sink.push(
                0,
                code,
                AttentionState::Unknown,
                owner,
                format!(
                    "check the pull request yourself, then: ivar feature status {root} --attention"
                ),
                root,
                Some(repo),
                None,
            );
        };
        if !live_pr {
            unknown(sink, "attention.pr_unknown", AttentionOwner::Unknown);
            continue;
        }
        let bare = layout.repo_bare(repo);
        let pr = match observe_pull_request(&bare, url) {
            Ok(pr) => pr,
            Err(_) => {
                unknown(sink, "attention.pr_unknown", AttentionOwner::Unknown);
                continue;
            }
        };
        if pr.state != "OPEN" {
            continue;
        }
        let selection = BTreeSet::from([repo.clone()]);
        let expected = build_repos(
            git,
            layout,
            manifest,
            feature,
            DeliveryMode::Push,
            &std::collections::BTreeMap::new(),
            &selection,
        )
        .ok()
        .and_then(|repos| repos.into_iter().next())
        .and_then(|delivery| delivery.source_sha);
        let (Some(expected), Some(head)) = (expected, pr.head_oid.clone()) else {
            unknown(sink, "attention.pr_unknown", AttentionOwner::Unknown);
            continue;
        };
        let observed = rfc3339_from_epoch_secs(sink.now as f64);
        let head_changed = |sink: &mut Sink| {
            sink.push(
                0,
                "attention.pr_head_changed",
                AttentionState::Review,
                AttentionOwner::Coordinator,
                format!("preview the delivery of the current branch: ivar feature deliver {root} --preview"),
                root,
                Some(repo),
                Some(&observed),
            );
        };
        if head != expected {
            head_changed(sink);
            continue;
        }
        let checks = required_checks(&bare, url);
        // CI belongs to the head it was read for: ask again, and drop it if
        // the head moved while the checks were being read.
        let still = observe_pull_request(&bare, url)
            .ok()
            .and_then(|again| again.head_oid);
        if still.as_deref() != Some(head.as_str()) {
            head_changed(sink);
            continue;
        }
        ci_item(root, repo, checks, &observed, sink);
    }
}

fn ci_item(
    root: &FeatureName,
    repo: &RepoName,
    checks: Result<Vec<crate::domain::feature::PrCheckResult>, Failure>,
    observed: &str,
    sink: &mut Sink,
) {
    let (code, state, owner, next) = match checks {
        Err(_) => (
            "attention.ci_unreadable",
            AttentionState::Unknown,
            AttentionOwner::Unknown,
            "check `gh auth status`, then read again".to_owned(),
        ),
        Ok(checks) if checks.is_empty() => (
            "attention.ci_absent",
            AttentionState::Unknown,
            AttentionOwner::Ci,
            "the pull request reports no required checks: confirm CI is configured".to_owned(),
        ),
        Ok(checks) => {
            let failing = |c: &&crate::domain::feature::PrCheckResult| {
                matches!(c.bucket.as_str(), "fail" | "cancel")
            };
            let pending = |c: &&crate::domain::feature::PrCheckResult| c.bucket == "pending";
            if checks.iter().any(|c| failing(&c)) {
                let mut names = String::new();
                for c in checks.iter().filter(failing) {
                    let _ = write!(names, " {}", c.name);
                }
                (
                    "attention.ci_failing",
                    AttentionState::Failed,
                    AttentionOwner::Coordinator,
                    format!("fix the failing checks ({}), then push", names.trim()),
                )
            } else if checks.iter().any(|c| pending(&c)) {
                (
                    "attention.ci_pending",
                    AttentionState::Running,
                    AttentionOwner::Ci,
                    "wait for the required checks".to_owned(),
                )
            } else if checks
                .iter()
                .all(|c| matches!(c.bucket.as_str(), "pass" | "skipping"))
            {
                (
                    "attention.ci_passing",
                    AttentionState::Clear,
                    AttentionOwner::Ci,
                    format!("ivar feature deliver {root} --preview"),
                )
            } else {
                (
                    "attention.ci_unreadable",
                    AttentionState::Unknown,
                    AttentionOwner::Unknown,
                    "a check reported a bucket ivar does not know: read it on GitHub".to_owned(),
                )
            }
        }
    };
    sink.push(
        0,
        code,
        state,
        owner,
        next,
        root,
        Some(repo),
        Some(observed),
    );
}

/// Pairs of repos the graph links across repos, at most
/// [`MAX_SUGGESTIONS`], strongest first. A missing, old or unreadable graph
/// yields none, and never changes any other item.
fn contract_suggestions(layout: &Layout, root: &Feature) -> Vec<ContractSuggestion> {
    let path = layout.graph_db();
    if !Utf8Path::new(path.as_str()).exists() {
        return Vec::new();
    }
    let Ok(db) = GraphDb::open_read_only(path.as_std_path()) else {
        return Vec::new();
    };
    let Ok(mut stmt) = db.conn().prepare(
        "SELECT e.repo, s.repo, e.kind, MAX(e.confidence), COUNT(*)
         FROM edges e JOIN symbols s ON s.id = e.to_symbol_id
         WHERE e.repo != s.repo
         GROUP BY e.repo, s.repo, e.kind
         ORDER BY MAX(e.confidence) DESC, COUNT(*) DESC, e.repo, s.repo, e.kind",
    ) else {
        return Vec::new();
    };
    let Ok(rows) = stmt.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, f64>(3)?,
            row.get::<_, i64>(4)?,
        ))
    }) else {
        return Vec::new();
    };
    rows.flatten()
        .filter_map(|(from, to, kind, confidence, edges)| {
            let (from, to) = (RepoName::new(from).ok()?, RepoName::new(to).ok()?);
            (root.promotions.contains_key(&from) || root.promotions.contains_key(&to)).then(|| {
                ContractSuggestion {
                    from,
                    to,
                    kind,
                    confidence,
                    edges: u64::try_from(edges).unwrap_or(0),
                }
            })
        })
        .take(MAX_SUGGESTIONS)
        .collect()
}

#[cfg(test)]
#[path = "../../../tests/unit/action/feature/attention.rs"]
mod tests;
