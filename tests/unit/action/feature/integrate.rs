//! Unit tests for `crate::action::feature::integrate` — leaves-first,
//! partial, resumable child integration.
//!
//! Physically located here but compiled inside the library crate via `#[path]`
//! so `use super::*` reaches private parent items.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8PathBuf;

use super::receipts::{parent_checks_pending, persist_receipt};
use super::*;
use crate::action::feature::create::CreateInput;
use crate::action::feature::create::create as create_action;
use crate::action::feature::promote::{self, PromoteInput};
use crate::action::feature::verification;
use crate::action::hall::{self, InitInput};
use crate::action::plan::approve as plan_approve;
use crate::action::plan::create as plan_create;
use crate::domain::feature::{
    Feature, IntegrationStrategy, IntegrationVia, RunBaseline, RunId, RunReceipt,
    VerificationEvidence, WorktreeState,
};
use crate::domain::name::{BranchName, HallName, RepoName, SessionId};
use crate::domain::provider::Provider;
use crate::domain::session::rfc3339_now;
use crate::error::Status;
use crate::store::manifest::{Manifest, Providers, Repo};
use crate::test_support::{git, hall_root, seeded_repo};

/// A hall with one seeded repo declared, a parent and a child feature, the
/// repo promoted into both, a commit on the child, and the child's plan gate
/// approved. `checks` become the api repo's ordered verification checks.
/// Built once per `checks` and copied into each test.
fn seeded_child_hall(checks: &[&str]) -> (tempfile::TempDir, Utf8PathBuf) {
    crate::test_support::copied_hall(
        &format!("integrate:child:{}", checks.join("\u{1f}")),
        || build_seeded_child_hall(checks),
    )
}

fn build_seeded_child_hall(checks: &[&str]) -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    hall::init(
        &ctx,
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: Some("acme".to_owned()),
            provider: None,
            git: false,
            origin: None,
        },
    )
    .unwrap();

    let origin = seeded_repo(&root.parent().unwrap().join("origins/api"), "main");
    let layout = Layout::at(root.clone());
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![
            Repo::new(
                RepoName::new("api").unwrap(),
                origin.as_str(),
                BranchName::new("main").unwrap(),
            )
            .with_checks(checks.iter().map(|c| c.to_string()).collect()),
        ],
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    create_action(
        &ctx,
        CreateInput {
            name: "parent".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    create_action(
        &ctx,
        CreateInput {
            name: "child".to_owned(),
            branch: None,
            base: None,
            parent: Some("parent".to_owned()),
            via: None,
            strategy: None,
        },
    )
    .unwrap();

    for feature in ["parent", "child"] {
        promote::promote(
            &ctx,
            PromoteInput {
                feature: feature.to_owned(),
                repo: "api".to_owned(),
                base: None,
            },
        )
        .unwrap();
    }

    // A commit on the child so there is something to integrate.
    let child_wt = layout.repo_worktree(
        &RepoName::new("api").unwrap(),
        &BranchName::new("child").unwrap(),
    );
    std::fs::write(child_wt.join("work.md"), "work\n").unwrap();
    git(&child_wt, &["add", "work.md"]);
    git(&child_wt, &["commit", "-m", "child work"]);

    approve_plan(&ctx, "child");

    (guard, root)
}

/// Scaffold the child's SPDD artifacts and approve the plan gate.
fn approve_plan(ctx: &Ctx, feature: &str) {
    plan_create::create(
        ctx,
        plan_create::CreateInput {
            feature: feature.to_owned(),
            artifacts: Vec::new(),
        },
    )
    .unwrap();
    for gate in ["requirements", "analysis", "plan"] {
        plan_approve::approve(
            ctx,
            plan_approve::ApproveInput {
                feature: feature.to_owned(),
                gate: gate.to_owned(),
            },
        )
        .unwrap();
    }
}

fn integrate_input(feature: &str) -> IntegrateInput {
    IntegrateInput {
        feature: feature.to_owned(),
        via: None,
        strategy: None,
        name: None,
    }
}

fn api() -> RepoName {
    RepoName::new("api").unwrap()
}

// -- preflight refusals ------------------------------------------------------

#[test]
fn integrate_refuses_a_root_with_the_deliver_command() {
    let (_guard, root) = seeded_child_hall(&["true"]);
    let ctx = Ctx::new(root);

    let failure = integrate(&ctx, integrate_input("parent")).unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
    assert_eq!(failure.code, "integration.root_refused");
    assert_eq!(
        failure.fix_actions[0].command.as_deref(),
        Some("ivar feature deliver parent")
    );
}

#[test]
fn integrate_requires_the_plan_gate() {
    let (guard, root) = seeded_child_hall(&["true"]);
    let _ = guard;
    let ctx = Ctx::new(root.clone());

    // A fresh unapproved child: no plan gate.
    let layout = Layout::at(&root);
    let mut unapproved = Feature::new(
        FeatureName::new("unapproved").unwrap(),
        BranchName::new("unapproved").unwrap(),
    );
    unapproved.parent = Some(FeatureName::new("parent").unwrap());
    unapproved.write(&layout).unwrap();

    let failure = integrate(&ctx, integrate_input("unapproved")).unwrap_err();
    assert_eq!(failure.code, "integration.plan_not_approved");
    assert_eq!(
        failure.fix_actions[0].command.as_deref(),
        Some("ivar plan approve unapproved plan")
    );
}

#[test]
fn integrate_is_blocked_by_descendants_leaves_first() {
    let (guard, root) = seeded_child_hall(&["true"]);
    let _ = guard;
    let ctx = Ctx::new(root.clone());

    // A leaf under the child blocks the child.
    let layout = Layout::at(&root);
    let mut leaf = Feature::new(
        FeatureName::new("leaf").unwrap(),
        BranchName::new("leaf").unwrap(),
    );
    leaf.parent = Some(FeatureName::new("child").unwrap());
    leaf.write(&layout).unwrap();

    let failure = integrate(&ctx, integrate_input("child")).unwrap_err();
    assert_eq!(failure.code, "feature.descendants_block");
    assert!(failure.actual.as_deref().unwrap().contains("leaf"));
    // Nothing moved: the parent branch is still at its base.
    let bare = layout.repo_bare(&api());
    let parent_sha = crate::git::System.revision_commit(&bare, "parent").unwrap();
    let main_sha = crate::git::System.revision_commit(&bare, "main").unwrap();
    assert_eq!(parent_sha, main_sha, "the parent must not move");
}

// -- the local journey -------------------------------------------------------

#[test]
fn local_squash_integrates_the_child_and_closes_it_integrated() {
    let (_guard, root) = seeded_child_hall(&["true"]);
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(&root);
    let bare = layout.repo_bare(&api());

    let report = integrate(&ctx, integrate_input("child")).unwrap();

    assert!(report.value.closed_integrated);
    assert_eq!(report.value.state.to_string(), "integrated");
    assert_eq!(report.value.policy.via.to_string(), "local");
    assert_eq!(report.value.policy.strategy.to_string(), "squash");
    assert_eq!(report.value.repos.len(), 1);
    assert_eq!(
        report.value.repos[0].status,
        RepoIntegrationStatus::Integrated
    );

    // The parent worktree now carries the child's work.
    let parent_wt = layout.repo_worktree(&api(), &BranchName::new("parent").unwrap());
    assert_eq!(
        std::fs::read_to_string(parent_wt.join("work.md")).unwrap(),
        "work\n"
    );

    // The receipt records source/target/result/evidence.
    let child = Feature::read(&layout, &FeatureName::new("child").unwrap())
        .unwrap()
        .unwrap();
    let receipt = child.promotions[&api()]
        .integration_receipt
        .clone()
        .unwrap();
    assert_eq!(receipt.target_branch.as_str(), "parent");
    assert_eq!(receipt.strategy, IntegrationStrategy::Squash);
    assert!(receipt.verification.passed());
    let parent_tip = crate::git::System.revision_commit(&bare, "parent").unwrap();
    assert_eq!(receipt.result_sha, parent_tip);

    // The child's branch and worktree are retained.
    let child_tip = crate::git::System.revision_commit(&bare, "child").unwrap();
    assert_eq!(receipt.source_sha, child_tip);
    assert!(
        std::fs::exists(layout.repo_worktree(&api(), &BranchName::new("child").unwrap())).unwrap()
    );

    // The close record says integrated.
    let record = read_close(&layout, &FeatureName::new("child").unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(record.outcome, "integrated");
}

#[test]
fn a_rerun_reuses_the_fresh_receipt_and_does_not_reopen() {
    let (_guard, root) = seeded_child_hall(&["true"]);
    let ctx = Ctx::new(root.clone());
    integrate(&ctx, integrate_input("child")).unwrap();
    let layout = Layout::at(&root);
    let bare = layout.repo_bare(&api());
    let parent_before = crate::git::System.revision_commit(&bare, "parent").unwrap();

    let report = integrate(&ctx, integrate_input("child")).unwrap();

    assert!(!report.value.closed_integrated, "a rerun never reopens");
    assert_eq!(report.value.repos[0].status, RepoIntegrationStatus::Reused);
    assert_eq!(
        crate::git::System.revision_commit(&bare, "parent").unwrap(),
        parent_before,
        "reuse moves nothing"
    );
}

#[test]
fn the_three_local_strategies_all_land_the_work() {
    for strategy in ["squash", "merge", "rebase"] {
        let (guard, root) = seeded_child_hall(&["true"]);
        let _ = guard;
        let ctx = Ctx::new(root.clone());
        let layout = Layout::at(&root);

        let report = integrate(
            &ctx,
            IntegrateInput {
                feature: "child".to_owned(),
                via: None,
                strategy: Some(strategy.to_owned()),
                name: None,
            },
        )
        .unwrap();

        assert!(
            report.value.closed_integrated,
            "{strategy} must close the child"
        );
        assert_eq!(report.value.policy.strategy.to_string(), strategy);
        let parent_wt = layout.repo_worktree(&api(), &BranchName::new("parent").unwrap());
        assert_eq!(
            std::fs::read_to_string(parent_wt.join("work.md")).unwrap(),
            "work\n",
            "{strategy} must land the work"
        );
    }
}
/// The subject of the parent branch's tip commit in the api repo.
fn parent_subject(root: &camino::Utf8Path) -> String {
    let bare = Layout::at(root.to_path_buf()).repo_bare(&api());
    let output = std::process::Command::new("git")
        .args([
            "--git-dir",
            bare.as_str(),
            "log",
            "-1",
            "--format=%s",
            "parent",
        ])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
fn local_squash_and_merge_commit_with_the_given_name() {
    for strategy in ["squash", "merge"] {
        let (_guard, root) = seeded_child_hall(&["true"]);
        let ctx = Ctx::new(root.clone());

        integrate(
            &ctx,
            IntegrateInput {
                feature: "child".to_owned(),
                via: None,
                strategy: Some(strategy.to_owned()),
                name: Some("feat: add checkout tax".to_owned()),
            },
        )
        .unwrap();

        assert_eq!(
            parent_subject(&root),
            "feat: add checkout tax",
            "{strategy}"
        );
    }
}

#[test]
fn without_a_name_the_commit_is_a_semantic_integrate_message() {
    for strategy in ["squash", "merge"] {
        let (_guard, root) = seeded_child_hall(&["true"]);
        let ctx = Ctx::new(root.clone());

        integrate(
            &ctx,
            IntegrateInput {
                strategy: Some(strategy.to_owned()),
                ..integrate_input("child")
            },
        )
        .unwrap();

        assert_eq!(parent_subject(&root), "feat: integrate child", "{strategy}");
    }
}

#[test]
fn a_name_carrying_ai_attribution_is_refused_before_the_parent_moves() {
    let (_guard, root) = seeded_child_hall(&["true"]);
    let ctx = Ctx::new(root.clone());
    let bare = Layout::at(root.clone()).repo_bare(&api());
    let before = crate::git::System.revision_commit(&bare, "parent").unwrap();

    let failure = integrate(
        &ctx,
        IntegrateInput {
            name: Some(
                "feat: add checkout tax\n\nCo-Authored-By: Claude <noreply@anthropic.com>"
                    .to_owned(),
            ),
            ..integrate_input("child")
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "integration.ai_attribution");
    assert_eq!(
        crate::git::System.revision_commit(&bare, "parent").unwrap(),
        before,
        "nothing moves"
    );
}

#[test]
fn a_check_failure_before_the_candidate_leaves_the_parent_untouched_and_records_no_receipt() {
    // The child's own ordered checks include a failing command ("exit 1"):
    // the run stops before the candidate exists, the parent never moves, and
    // no receipt is recorded.
    let (_guard, root) = seeded_child_hall(&["true", "exit 1"]);
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(&root);
    let bare = layout.repo_bare(&api());
    let parent_before = crate::git::System.revision_commit(&bare, "parent").unwrap();

    let report = integrate(&ctx, integrate_input("child")).unwrap();

    assert!(!report.value.closed_integrated);
    assert_eq!(report.value.repos[0].status, RepoIntegrationStatus::Failed);
    assert!(
        report.value.repos[0]
            .detail
            .as_deref()
            .unwrap()
            .contains("checks")
    );

    // Parent untouched; no receipt recorded; no staging directory left.
    assert_eq!(
        crate::git::System.revision_commit(&bare, "parent").unwrap(),
        parent_before
    );
    let child = Feature::read(&layout, &FeatureName::new("child").unwrap())
        .unwrap()
        .unwrap();
    assert!(child.promotions[&api()].integration_receipt.is_none());
    assert!(
        !std::fs::exists(
            layout
                .feature_dir(&FeatureName::new("child").unwrap())
                .join("integration")
        )
        .unwrap()
    );
}

#[rstest::rstest]
#[case::squash("squash")]
#[case::merge("merge")]
#[case::rebase("rebase")]
fn a_conflict_in_staging_names_no_line_of_the_removed_worktree(#[case] strategy: &str) {
    let (_guard, root) = seeded_child_hall(&["true"]);
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(&root);
    let parent_wt = layout.repo_worktree(&api(), &BranchName::new("parent").unwrap());
    std::fs::write(parent_wt.join("work.md"), "other\n").unwrap();
    git(&parent_wt, &["add", "work.md"]);
    git(&parent_wt, &["commit", "-m", "parent work"]);
    // The squash and merge candidates commit with the bare's own identity.
    let bare = layout.repo_bare(&api());
    git(&bare, &["config", "user.name", "Test"]);
    git(&bare, &["config", "user.email", "test@example.invalid"]);
    let mut input = integrate_input("child");
    input.strategy = Some(strategy.to_owned());

    let failure = match integrate(&ctx, input) {
        Err(failure) => failure,
        Ok(report) => panic!("expected a conflict, got {:?}", report.value.repos[0]),
    };

    // Only the sentence of the refusal is carried into the repo's failure.
    assert_eq!(failure.code, "integration.repo_failed");
    let said = failure.actual.unwrap();
    assert!(said.starts_with("api: `git "), "{said}");
    assert!(!said.contains("git -C"), "{said}");
}

// -- staleness orientation ---------------------------------------------------

#[test]
fn a_moved_source_after_integration_is_stale_and_blocks_with_orientation() {
    let (guard, root) = seeded_child_hall(&["true"]);
    let _ = guard;
    let ctx = Ctx::new(root.clone());
    integrate(&ctx, integrate_input("child")).unwrap();

    // The child branch moves after the integration closed it.
    let layout = Layout::at(&root);
    let child_wt = layout.repo_worktree(&api(), &BranchName::new("child").unwrap());
    std::fs::write(child_wt.join("more.md"), "more\n").unwrap();
    git(&child_wt, &["add", "more.md"]);
    git(&child_wt, &["commit", "-m", "more"]);

    let failure = integrate(&ctx, integrate_input("child")).unwrap_err();
    assert_eq!(failure.code, "feature.receipt_stale");
    assert!(
        failure.fix_actions.iter().any(|fix| fix
            .command
            .as_deref()
            .is_some_and(|c| c.contains("reset --hard"))),
        "the unsafe recorded-source restoration must be offered"
    );
}

#[path = "integrate_promotion.rs"]
mod promotion;

#[path = "integrate_resume.rs"]
mod resume;
