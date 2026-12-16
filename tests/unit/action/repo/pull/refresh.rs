//! Tests for the worktree refresh: detached heads, non-default worktrees and the setup re-run.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;

/// A default worktree left on a detached HEAD would let the fast-forward
/// move only HEAD; pull re-attaches it so `refs/heads/main` advances too.
#[test]
fn pull_reattaches_a_detached_default_worktree_and_advances_the_bare_ref() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    let worktree = root.join(".ivar/repos/api/main");
    let bare = root.join(".ivar/repos/api/.bare");
    git(&worktree, &["checkout", "--detach"]);
    origin_gains_commit(&root);

    let report = pull(&ctx, &PullInput::default()).unwrap();

    assert_eq!(status_of(&report, "api"), &PullStatus::Refreshed);
    let tip = git_out(&origin_path(&root, "api"), &["rev-parse", "main"]);
    assert_eq!(git_out(&bare, &["rev-parse", "main"]), tip);
    assert_eq!(
        git_out(&worktree, &["symbolic-ref", "--short", "HEAD"]),
        "main"
    );
}

#[test]
fn pull_skips_a_detached_default_worktree_with_unreachable_work() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    let worktree = root.join(".ivar/repos/api/main");
    let bare = root.join(".ivar/repos/api/.bare");
    git(&worktree, &["checkout", "--detach"]);
    std::fs::write(worktree.join("loose.txt"), "x\n").unwrap();
    git(&worktree, &["add", "loose.txt"]);
    git(&worktree, &["commit", "-m", "loose"]);
    let head = git_out(&worktree, &["rev-parse", "HEAD"]);
    let main_before = git_out(&bare, &["rev-parse", "main"]);
    origin_gains_commit(&root);

    let report = pull(&ctx, &PullInput::default()).unwrap();

    match status_of(&report, "api") {
        PullStatus::Skipped { reason, .. } => assert!(reason.contains("detached HEAD")),
        other => panic!("expected Skipped, got {other:?}"),
    }
    assert_eq!(git_out(&bare, &["rev-parse", "main"]), main_before);
    assert_eq!(git_out(&worktree, &["rev-parse", "HEAD"]), head);
}

/// Give the `api` origin a `develop` branch carrying `BASE.md` = `content`,
/// leaving the origin checked out on `main`.
fn commit_on_develop(origin: &Utf8Path, content: &str, create: bool) {
    if create {
        git(origin, &["checkout", "-b", "develop"]);
    } else {
        git(origin, &["checkout", "develop"]);
    }
    std::fs::write(origin.join("BASE.md"), content).unwrap();
    git(origin, &["add", "BASE.md"]);
    git(origin, &["commit", "-m", content.trim()]);
    git(origin, &["checkout", "main"]);
}

/// A synced `api` hall with a `develop` worktree added beside `main`.
fn hall_with_develop_worktree() -> (tempfile::TempDir, Utf8PathBuf, Utf8PathBuf) {
    let (guard, root) = hall_with(&[("api", "main")]);
    let origin = origin_path(&root, "api");
    commit_on_develop(&origin, "v0\n", true);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    let layout = Layout::at(root.clone());
    let api = RepoName::new("api").unwrap();
    let worktree = layout.repo_worktree(&api, &BranchName::new("develop").unwrap());
    git::System
        .add_worktree(&layout.repo_bare(&api), &worktree, "develop")
        .unwrap();
    (guard, root, worktree)
}

/// The base-worktree refresh: a non-default branch's worktree catches up to
/// the origin's new tip, through a read-only guard that is re-applied.
#[test]
fn refresh_worktree_advances_a_non_default_branch_and_reapplies_the_guard() {
    let (_guard, root, worktree) = hall_with_develop_worktree();
    commit_on_develop(&origin_path(&root, "api"), "v1\n", false);
    fs::clear_write_bits(&worktree).unwrap();

    let status = refresh_worktree(
        &git::System,
        &worktree,
        &BranchName::new("develop").unwrap(),
    );

    assert_eq!(status, PullStatus::Refreshed);
    assert_eq!(
        std::fs::read_to_string(worktree.join("BASE.md")).unwrap(),
        "v1\n"
    );
    assert_eq!(
        fs::unix_mode(&worktree).unwrap().unwrap() & 0o222,
        0,
        "the read-only guard must be re-applied after the refresh"
    );
    assert_eq!(
        std::fs::read_to_string(root.join(".ivar/repos/api/main/README.md")).unwrap(),
        "seed\n",
        "the default worktree is not this refresh's business"
    );
    fs::restore_write_bits(&worktree).unwrap();
}

#[test]
fn refresh_worktree_of_a_missing_worktree_fails_naming_it() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let missing = root.join(".ivar/repos/api/develop");

    let status = refresh_worktree(&git::System, &missing, &BranchName::new("develop").unwrap());

    assert_eq!(
        status,
        PullStatus::Failed {
            reason: format!("no worktree at `{missing}`"),
        }
    );
}

#[test]
fn refresh_worktree_skips_a_diverged_branch_naming_it() {
    let (_guard, root, worktree) = hall_with_develop_worktree();
    git(&worktree, &["commit", "--allow-empty", "-m", "local drift"]);
    commit_on_develop(&origin_path(&root, "api"), "v1\n", false);

    let status = refresh_worktree(
        &git::System,
        &worktree,
        &BranchName::new("develop").unwrap(),
    );

    assert!(
        matches!(
            &status,
            PullStatus::Skipped { reason, divergence: None }
                if reason.starts_with("cannot fast-forward `develop`: ")
        ),
        "got {status:?}"
    );
}

fn write_setup_script(root: &Utf8Path, repo_name: &str, content: &str) {
    fs::ensure_dir(&root.join(".ivar/setups")).unwrap();
    fs::write_text(&root.join(format!(".ivar/setups/{repo_name}.sh")), content).unwrap();
}

#[test]
fn pull_that_advances_head_runs_the_setup_script() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    write_setup_script(&root, "api", "#!/usr/bin/env bash\ntouch setup-ran\n");

    origin_gains_commit(&root);

    let report = pull(&ctx, &PullInput::default()).unwrap();

    assert!(report.is_clean());
    assert_eq!(status_of(&report, "api"), &PullStatus::Refreshed);
    assert!(
        root.join(".ivar/repos/api/main/setup-ran").exists(),
        "pull that advances HEAD must run the setup script"
    );
    let repo_pull = report
        .value
        .repos
        .iter()
        .find(|r| r.repo.as_str() == "api")
        .unwrap();
    assert!(repo_pull.setup.is_some());
}

#[test]
fn pull_with_nothing_new_does_not_run_setup() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    write_setup_script(&root, "api", "#!/usr/bin/env bash\ntouch setup-ran\n");

    let report = pull(&ctx, &PullInput::default()).unwrap();

    assert!(report.is_clean());
    assert_eq!(status_of(&report, "api"), &PullStatus::Refreshed);
    assert!(
        !root.join(".ivar/repos/api/main/setup-ran").exists(),
        "pull with nothing new (HEAD did not move) must not run setup"
    );
    let repo_pull = report
        .value
        .repos
        .iter()
        .find(|r| r.repo.as_str() == "api")
        .unwrap();
    assert!(repo_pull.setup.is_none());
}

#[test]
fn failing_setup_script_is_reported_and_exits_non_zero_while_branch_is_refreshed() {
    let (_guard, root) = hall_with(&[("api", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    write_setup_script(&root, "api", "#!/usr/bin/env bash\nexit 1\n");

    origin_gains_commit(&root);

    let report = pull(&ctx, &PullInput::default()).unwrap();

    assert!(!report.is_clean());
    assert_eq!(status_of(&report, "api"), &PullStatus::Refreshed);
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == "repo.pull_setup_failed" && w.subject == "api"),
        "failing setup script must produce a warning"
    );
    let repo_pull = report
        .value
        .repos
        .iter()
        .find(|r| r.repo.as_str() == "api")
        .unwrap();
    assert!(repo_pull.setup.is_some());
    assert_eq!(
        repo_pull.setup.as_ref().unwrap().change,
        crate::action::sync::Change::Failed
    );
}

/// Two refreshes of the same hall at once take the per-repo lock in turn, so
/// neither loses git's ref lock and both leave the worktree at the origin tip.
#[test]
fn two_simultaneous_refreshes_both_end_refreshed_at_the_origin_tip() {
    let (_guard, root) = hall_with(&[("api", "main"), ("web", "main")]);
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    origin_gains_commit(&root);
    let layout = Layout::at(root.clone());
    let manifest = read_manifest(&layout).unwrap();

    let results: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    super::refresh::refresh_all(
                        &git::System,
                        &layout,
                        &manifest,
                        &crate::infra::progress::Silent,
                    )
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    for run in &results {
        for (name, status) in run {
            assert_eq!(status, &PullStatus::Refreshed, "{name}");
        }
    }
    for name in ["api", "web"] {
        let tip = git_out(&origin_path(&root, name), &["rev-parse", "main"]);
        let worktree = root.join(format!(".ivar/repos/{name}/main"));
        assert_eq!(git_out(&worktree, &["rev-parse", "HEAD"]), tip, "{name}");
    }
}
