//! Attention items for a feature's recorded pull requests and their CI.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::sink::{Finding, Sink};
use super::{AttentionOwner, AttentionState};
use crate::action::feature::deliver::repos::build_repos;
use crate::action::feature::pull_requests::{observe_pull_request, required_checks};
use crate::domain::feature::{DeliveryMode, Feature};
use crate::domain::name::{FeatureName, RepoName};
use crate::error::Failure;
use crate::git::Git;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

/// Recorded pull requests of one feature: head first, CI only for the
/// expected head. Only a pull request the forge reports open yields items; one
/// that cannot be read is `unknown`, since its state is then not known.
pub(super) fn pull_request_items(
    git: &impl Git,
    layout: &Layout,
    manifest: &Manifest,
    feature: &Feature,
    depth: usize,
    sink: &mut Sink,
) {
    let name = &feature.name;
    for (repo, promotion) in &feature.promotions {
        let Some(url) = &promotion.pr_url else {
            continue;
        };
        let unknown = |sink: &mut Sink, code: &'static str| {
            sink.push(
                depth,
                Finding::new(
                    (
                        code,
                        AttentionState::Unknown,
                        AttentionOwner::Unknown,
                        format!(
                            "check the pull request yourself, then: ivar feature status {name} --attention"
                        ),
                    ),
                    name,
                )
                .repo(repo),
            );
        };
        let bare = layout.repo_bare(repo);
        let Ok(pr) = observe_pull_request(&bare, url) else {
            unknown(sink, "attention.pr_unknown");
            continue;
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
        let Some(expected) = expected else {
            unknown(sink, "attention.pr_expected_unknown");
            continue;
        };
        let Some(head) = pr.head_oid else {
            unknown(sink, "attention.pr_unknown");
            continue;
        };
        let observed = sink.observed_now();
        let head_changed = |sink: &mut Sink| {
            sink.push(
                depth,
                Finding::new(
                    (
                        "attention.pr_head_changed",
                        AttentionState::Review,
                        AttentionOwner::Coordinator,
                        format!(
                            "preview the delivery of the current branch: ivar feature deliver {name} --preview"
                        ),
                    ),
                    name,
                )
                .repo(repo)
                .observed(Some(&observed)),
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
        ci_item(name, repo, depth, checks, &observed, sink);
    }
}

pub(super) fn ci_item(
    root: &FeatureName,
    repo: &RepoName,
    depth: usize,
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
        depth,
        Finding::new((code, state, owner, next), root)
            .repo(repo)
            .observed(Some(observed)),
    );
}
