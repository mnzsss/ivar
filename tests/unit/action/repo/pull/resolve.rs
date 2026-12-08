//! Tests for `--diagnose` and `--resolve` on a default branch that cannot fast-forward.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;

/// The "skipped" case: a default branch that diverged locally cannot be
/// fast-forwarded — it is reported and skipped, never failed and never
/// clobbered.
#[test]
fn a_non_fast_forward_branch_is_skipped_not_failed() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    // The default worktree gains a local commit while the origin moves
    // elsewhere — the fetch succeeds, the fast-forward cannot.
    let worktree = root.join(".ivar/repos/api/main");
    git(&worktree, &["commit", "--allow-empty", "-m", "local drift"]);
    let origin = origin_path(&root, "api");
    std::fs::write(origin.join("CHANGELOG.md"), "v1\n").unwrap();
    git(&origin, &["add", "CHANGELOG.md"]);
    git(&origin, &["commit", "-m", "v1"]);

    let report = pull(&ctx, &PullInput::default()).unwrap();

    assert!(!report.is_clean());
    assert!(matches!(
        status_of(&report, "api"),
        PullStatus::Skipped { reason, .. } if !reason.is_empty()
    ));
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.subject == "api" && warning.code == "repo.pull_skipped"),
        "a skipped repo must surface as a warning"
    );
}

/// `--diagnose` reports the local-only and remote-only commits of a skipped
/// branch, read-only — the detail that tells a human whether the local
/// commits are genuinely theirs or already re-landed upstream.
#[test]
fn diagnose_reports_the_local_and_remote_commits_of_a_diverged_branch() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    // Local commits the remote does not have…
    let worktree = root.join(".ivar/repos/api/main");
    git(&worktree, &["commit", "--allow-empty", "-m", "local one"]);
    git(&worktree, &["commit", "--allow-empty", "-m", "local two"]);
    // …and remote commits the local does not have.
    let origin = origin_path(&root, "api");
    std::fs::write(origin.join("CHANGELOG.md"), "v1\n").unwrap();
    git(&origin, &["add", "CHANGELOG.md"]);
    git(&origin, &["commit", "-m", "remote one"]);

    let report = pull(
        &ctx,
        &PullInput {
            repo: Some("api".to_owned()),
            diagnose: true,
            resolve: false,
        },
    )
    .unwrap();

    let divergence = match status_of(&report, "api") {
        PullStatus::Skipped {
            divergence: Some(divergence),
            ..
        } => divergence,
        other => panic!("expected a diagnosed skip, got {other:?}"),
    };
    assert_eq!(divergence.ahead(), 2, "two local-only commits");
    assert_eq!(divergence.behind(), 1, "one remote-only commit");
    let local_subjects: Vec<_> = divergence
        .local_only
        .iter()
        .map(|commit| commit.subject.as_str())
        .collect();
    assert_eq!(local_subjects, vec!["local two", "local one"]);
    assert_eq!(divergence.remote_only[0].subject, "remote one");
}

/// Without `--diagnose` the skip carries no divergence detail, keeping the
/// default surface and JSON unchanged.
#[test]
fn a_skip_without_diagnose_carries_no_divergence() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    let worktree = root.join(".ivar/repos/api/main");
    git(&worktree, &["commit", "--allow-empty", "-m", "local drift"]);
    let origin = origin_path(&root, "api");
    std::fs::write(origin.join("CHANGELOG.md"), "v1\n").unwrap();
    git(&origin, &["add", "CHANGELOG.md"]);
    git(&origin, &["commit", "-m", "v1"]);

    let report = pull(&ctx, &PullInput::default()).unwrap();

    assert!(matches!(
        status_of(&report, "api"),
        PullStatus::Skipped {
            divergence: None,
            ..
        }
    ));
}

/// `--resolve` resets a diverged default branch to the remote tip when every
/// local commit is a duplicate of work already upstream — here, two local
/// commits re-landed upstream as a single squash. Nothing local is lost.
#[test]
fn resolve_resets_a_branch_whose_local_commits_were_squashed_upstream() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    // Two local commits…
    let worktree = root.join(".ivar/repos/api/main");
    std::fs::write(worktree.join("f.txt"), "line1\n").unwrap();
    git(&worktree, &["add", "f.txt"]);
    git(&worktree, &["commit", "-m", "local A"]);
    std::fs::write(worktree.join("f.txt"), "line1\nline2\n").unwrap();
    git(&worktree, &["add", "f.txt"]);
    git(&worktree, &["commit", "-m", "local B"]);
    let local_tip = head_of(&worktree);

    // …re-landed upstream as a single squash, plus an unrelated remote commit.
    let origin = origin_path(&root, "api");
    std::fs::write(origin.join("f.txt"), "line1\nline2\n").unwrap();
    git(&origin, &["add", "f.txt"]);
    git(&origin, &["commit", "-m", "squash of A+B"]);
    std::fs::write(origin.join("extra.txt"), "extra\n").unwrap();
    git(&origin, &["add", "extra.txt"]);
    git(&origin, &["commit", "-m", "unrelated upstream"]);
    let remote_tip = head_of(&origin);

    let report = pull(
        &ctx,
        &PullInput {
            repo: Some("api".to_owned()),
            diagnose: false,
            resolve: true,
        },
    )
    .unwrap();

    assert_eq!(status_of(&report, "api"), &PullStatus::Resolved);
    assert!(
        report.is_clean(),
        "a resolved repo is a success, not a warning"
    );
    // The branch was reset to the remote tip — the duplicate local commits are
    // gone but their content is preserved upstream.
    assert_eq!(
        head_of(&worktree),
        remote_tip,
        "the branch must sit at the remote tip"
    );
    assert_ne!(local_tip, remote_tip);
    assert_eq!(
        std::fs::read_to_string(worktree.join("f.txt")).unwrap(),
        "line1\nline2\n",
        "the duplicated content must still be present"
    );
}

/// `--resolve` does not touch a branch with genuine local work — work that was
/// never re-landed upstream. It is reported as skipped (with diagnosis, since
/// resolve implies diagnose) and the commit is left intact.
#[test]
fn resolve_does_not_touch_a_branch_with_genuine_local_work() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    let worktree = root.join(".ivar/repos/api/main");
    std::fs::write(worktree.join("f.txt"), "genuine\n").unwrap();
    git(&worktree, &["add", "f.txt"]);
    git(&worktree, &["commit", "-m", "genuine local work"]);
    let local_tip = head_of(&worktree);

    let origin = origin_path(&root, "api");
    std::fs::write(origin.join("r.txt"), "remote\n").unwrap();
    git(&origin, &["add", "r.txt"]);
    git(&origin, &["commit", "-m", "remote work"]);

    let report = pull(
        &ctx,
        &PullInput {
            repo: Some("api".to_owned()),
            diagnose: false,
            resolve: true,
        },
    )
    .unwrap();

    assert!(matches!(
        status_of(&report, "api"),
        PullStatus::Skipped {
            divergence: Some(_),
            ..
        }
    ));
    assert_eq!(
        head_of(&worktree),
        local_tip,
        "genuine local work must never be reset away"
    );
    assert_eq!(
        std::fs::read_to_string(worktree.join("f.txt")).unwrap(),
        "genuine\n"
    );
}

/// `--resolve` never resets a dirty worktree — the reset would discard
/// uncommitted work that never reached the remote.
#[test]
fn resolve_does_not_reset_a_dirty_worktree() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    let worktree = root.join(".ivar/repos/api/main");
    std::fs::write(worktree.join("f.txt"), "line1\n").unwrap();
    git(&worktree, &["add", "f.txt"]);
    git(&worktree, &["commit", "-m", "local A"]);
    // Uncommitted change makes the worktree dirty.
    std::fs::write(worktree.join("f.txt"), "line1\nUNCOMMITTED\n").unwrap();

    let origin = origin_path(&root, "api");
    std::fs::write(origin.join("f.txt"), "line1\n").unwrap();
    git(&origin, &["add", "f.txt"]);
    git(&origin, &["commit", "-m", "squash of A"]);

    let report = pull(
        &ctx,
        &PullInput {
            repo: Some("api".to_owned()),
            diagnose: false,
            resolve: true,
        },
    )
    .unwrap();

    assert!(matches!(
        status_of(&report, "api"),
        PullStatus::Skipped { .. }
    ));
    assert_eq!(
        std::fs::read_to_string(worktree.join("f.txt")).unwrap(),
        "line1\nUNCOMMITTED\n",
        "the uncommitted change must survive"
    );
}

/// A repo that is merely behind (fast-forwardable) refreshes under `--resolve`
/// exactly as it would without it — resolve only kicks in on divergence.
#[test]
fn resolve_leaves_a_fast_forwardable_repo_refreshed() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    let origin = origin_path(&root, "api");
    std::fs::write(origin.join("CHANGELOG.md"), "v1\n").unwrap();
    git(&origin, &["add", "CHANGELOG.md"]);
    git(&origin, &["commit", "-m", "v1"]);

    let report = pull(
        &ctx,
        &PullInput {
            repo: Some("api".to_owned()),
            diagnose: false,
            resolve: true,
        },
    )
    .unwrap();

    assert_eq!(status_of(&report, "api"), &PullStatus::Refreshed);
}

/// `--resolve` refuses for two different reasons — uncommitted work, or local
/// commits that are not duplicates of upstream — and both currently arrive as
/// the same "cannot fast-forward" sentence. A user cannot tell which they have,
/// and the two have different recoveries.
#[test]
fn resolve_blocked_by_dirt_says_so_and_points_at_a_safe_action() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    // Diverged *and* dirty: the branch cannot fast-forward, and `--resolve`
    // must not reset over the uncommitted file.
    let worktree = root.join(".ivar/repos/api/main");
    git(&worktree, &["commit", "--allow-empty", "-m", "local drift"]);
    std::fs::write(worktree.join("README.md"), "precious\n").unwrap();
    let origin = origin_path(&root, "api");
    std::fs::write(origin.join("CHANGELOG.md"), "v1\n").unwrap();
    git(&origin, &["add", "CHANGELOG.md"]);
    git(&origin, &["commit", "-m", "v1"]);

    let report = pull(
        &ctx,
        &PullInput {
            resolve: true,
            ..Default::default()
        },
    )
    .unwrap();

    let PullStatus::Skipped { reason, .. } = status_of(&report, "api") else {
        panic!("a dirty diverged worktree must skip");
    };
    assert!(
        reason.contains("uncommitted"),
        "the blocker must be named as dirt: {reason}"
    );
    assert!(
        reason.contains("git status") || reason.contains("git stash"),
        "dirt must point at a safe way to inspect or park it: {reason}"
    );

    // The whole point of refusing: the work is still there.
    assert_eq!(
        std::fs::read_to_string(worktree.join("README.md")).unwrap(),
        "precious\n",
        "--resolve must not discard uncommitted work"
    );
}

/// Clean, but the local commits are genuine work rather than duplicates of
/// what is upstream. Nothing here is safe to reset, and saying "uncommitted"
/// would send the user looking for changes that do not exist.
#[test]
fn resolve_blocked_by_real_divergence_names_divergence_not_dirt() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    let worktree = root.join(".ivar/repos/api/main");
    std::fs::write(worktree.join("local.md"), "local work\n").unwrap();
    git(&worktree, &["add", "local.md"]);
    git(&worktree, &["commit", "-m", "genuine local work"]);
    let origin = origin_path(&root, "api");
    std::fs::write(origin.join("CHANGELOG.md"), "v1\n").unwrap();
    git(&origin, &["add", "CHANGELOG.md"]);
    git(&origin, &["commit", "-m", "v1"]);

    let report = pull(
        &ctx,
        &PullInput {
            resolve: true,
            ..Default::default()
        },
    )
    .unwrap();

    let PullStatus::Skipped { reason, .. } = status_of(&report, "api") else {
        panic!("genuine divergence must skip");
    };
    assert!(
        reason.contains("diverged"),
        "the blocker must be named as divergence: {reason}"
    );
    assert!(
        reason.contains("--diagnose"),
        "divergence must point at the flag that explains it: {reason}"
    );
    assert!(
        !reason.contains("uncommitted"),
        "there is nothing uncommitted here: {reason}"
    );
}
