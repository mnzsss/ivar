#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8PathBuf;

use super::*;
use crate::action::feature::create::CreateInput;
use crate::action::feature::create::create as create_action;
use crate::action::feature::promote::{self, PromoteInput};
use crate::action::hall::{self, InitInput};
use crate::domain::name::{BranchName, HallName};
use crate::domain::provider::Provider;
use crate::error::{Status, WriteHuman};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::manifest::{Manifest, Providers, Repo};
use crate::test_support::{git, hall_root, seeded_repo};

/// A hall with one seeded repo declared, a feature created, and the repo
/// promoted. Committer identity is set on the bare clone (shared by its
/// worktrees) so `git rebase` — which runs through `git::System`, not the
/// `-c`-flagged test helper — can create its commits on any machine.
fn hall_with_promoted_feature() -> (tempfile::TempDir, Utf8PathBuf) {
    crate::test_support::copied_hall("rebase:promoted", build_hall_with_promoted_feature)
}

fn build_hall_with_promoted_feature() -> (tempfile::TempDir, Utf8PathBuf) {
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

    let origin = seeded_repo(&root.parent().unwrap().join("origins").join("api"), "main");
    let layout = Layout::at(root.clone());
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![Repo::new(
            RepoName::new("api").unwrap(),
            origin.as_str(),
            BranchName::new("main").unwrap(),
        )],
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();

    create_action(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    promote::promote(
        &ctx,
        PromoteInput {
            feature: "checkout".to_owned(),
            repo: "api".to_owned(),
            base: None,
        },
    )
    .unwrap();

    git(
        &root.join(".ivar/repos/api/.bare"),
        &["config", "user.name", "ivar tests"],
    );
    git(
        &root.join(".ivar/repos/api/.bare"),
        &["config", "user.email", "tests@ivar.invalid"],
    );

    (guard, root)
}

/// A hall with two branches in the seeded repo — `main`, and `develop`,
/// which carries a commit `main` does not have — a feature created with
/// `base` as given, and the repo promoted onto it. Committer identity is set
/// on the bare clone as in [`hall_with_promoted_feature`].
fn hall_with_promoted_feature_based_on(base: Option<&str>) -> (tempfile::TempDir, Utf8PathBuf) {
    crate::test_support::copied_hall(&format!("rebase:based:{}", base.unwrap_or("")), || {
        build_hall_with_promoted_feature_based_on(base)
    })
}

fn build_hall_with_promoted_feature_based_on(
    base: Option<&str>,
) -> (tempfile::TempDir, Utf8PathBuf) {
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

    let origin = seeded_repo(&root.parent().unwrap().join("origins").join("api"), "main");
    git(&origin, &["checkout", "-b", "develop"]);
    std::fs::write(origin.join("develop-only.txt"), "develop\n").unwrap();
    git(&origin, &["add", "develop-only.txt"]);
    git(&origin, &["commit", "-m", "develop work"]);
    git(&origin, &["checkout", "main"]);

    let layout = Layout::at(root.clone());
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![Repo::new(
            RepoName::new("api").unwrap(),
            origin.as_str(),
            BranchName::new("main").unwrap(),
        )],
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();

    create_action(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: base.map(str::to_owned),
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    promote::promote(
        &ctx,
        PromoteInput {
            feature: "checkout".to_owned(),
            repo: "api".to_owned(),
            base: None,
        },
    )
    .unwrap();

    git(
        &root.join(".ivar/repos/api/.bare"),
        &["config", "user.name", "ivar tests"],
    );
    git(
        &root.join(".ivar/repos/api/.bare"),
        &["config", "user.email", "tests@ivar.invalid"],
    );

    (guard, root)
}

/// Default input: remote-first, every promoted repo.
fn rebase_input(name: &str) -> RebaseInput {
    RebaseInput {
        name: name.to_owned(),
        onto: None,
        repos: Vec::new(),
        offline: false,
        mode: RebaseMode::default(),
    }
}

/// `--offline`: the local base ref, no network call. For tests that
/// advance the hall's *local* `main` — the origin did not move, so a
/// remote-first rebase would (correctly) not replay those commits.
fn offline_input(name: &str) -> RebaseInput {
    RebaseInput {
        offline: true,
        ..rebase_input(name)
    }
}

/// The origin repo the seeded hall cloned `api` from.
fn origin_of(root: &Utf8PathBuf, repo: &str) -> Utf8PathBuf {
    root.parent().unwrap().join("origins").join(repo)
}

/// A commit on the origin's `main` the hall has not fetched — a PR merged
/// on the remote after the last `ivar sync` (issue #156).
fn advance_origin_main(root: &Utf8PathBuf) {
    git(
        &origin_of(root, "api"),
        &["commit", "--allow-empty", "-m", "origin work"],
    );
}

fn commit_feature_work(root: &Utf8PathBuf) -> Utf8PathBuf {
    let feature_wt = root.join(".ivar/repos/api/checkout");
    std::fs::write(feature_wt.join("feat.txt"), "feature\n").unwrap();
    git(&feature_wt, &["add", "feat.txt"]);
    git(&feature_wt, &["commit", "-m", "feature work"]);
    feature_wt
}

fn log_subjects(worktree: &Utf8PathBuf) -> String {
    let out = std::process::Command::new("git")
        .args(["-C", worktree.as_str(), "log", "--format=%s"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn head_of(worktree: &Utf8PathBuf) -> String {
    let out = std::process::Command::new("git")
        .args(["-C", worktree.as_str(), "rev-parse", "HEAD"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// A hall with `repos` declared (each seeded on `main`), feature
/// `checkout` created, and every repo promoted onto it.
fn hall_with_promoted_repos(repos: &[&str]) -> (tempfile::TempDir, Utf8PathBuf) {
    crate::test_support::copied_hall(&format!("rebase:repos:{}", repos.join(",")), || {
        build_hall_with_promoted_repos(repos)
    })
}

fn build_hall_with_promoted_repos(repos: &[&str]) -> (tempfile::TempDir, Utf8PathBuf) {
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

    let declared = repos
        .iter()
        .map(|name| {
            let origin = seeded_repo(&origin_of(&root, name), "main");
            Repo::new(
                RepoName::new(*name).unwrap(),
                origin.as_str(),
                BranchName::new("main").unwrap(),
            )
        })
        .collect();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        declared,
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();

    create_action(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    for name in repos {
        promote::promote(
            &ctx,
            PromoteInput {
                feature: "checkout".to_owned(),
                repo: (*name).to_owned(),
                base: None,
            },
        )
        .unwrap();
        let bare = root.join(format!(".ivar/repos/{name}/.bare"));
        git(&bare, &["config", "user.name", "ivar tests"]);
        git(&bare, &["config", "user.email", "tests@ivar.invalid"]);
    }
    (guard, root)
}

/// Attach a passing integration receipt to `repo`'s promotion, which makes
/// `ensure_promotion_mutable` refuse it.
fn lock_promotion(root: &Utf8PathBuf, repo: &str) {
    let layout = Layout::at(root.clone());
    let mut feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    feature
        .promotions
        .get_mut(&RepoName::new(repo).unwrap())
        .unwrap()
        .integration_receipt = Some(crate::domain::feature::IntegrationReceipt {
        source_sha: "111".to_owned(),
        target_branch: BranchName::new("main").unwrap(),
        result_sha: "222".to_owned(),
        via: crate::domain::feature::IntegrationVia::Local,
        strategy: crate::domain::feature::IntegrationStrategy::Squash,
        pr_url: None,
        verification: crate::domain::feature::VerificationEvidence {
            command_fingerprint: "checks-v1".to_owned(),
            child: Vec::new(),
            parent: Vec::new(),
            pr_checks: Vec::new(),
            verified_at: "2026-10-06T12:00:00Z".to_owned(),
        },
    });
    feature.write(&layout).unwrap();
}

/// Commit directly in the default-branch worktree — which advances the
/// shared `main` ref — so the feature branch has something to rebase onto.
fn advance_main(root: &Utf8PathBuf) {
    let worktree = root.join(".ivar/repos/api/main");
    git(
        &worktree,
        &[
            "-c",
            "user.name=ivar tests",
            "-c",
            "user.email=tests@ivar.invalid",
            "commit",
            "--allow-empty",
            "-m",
            "main work",
        ],
    );
}

#[test]
fn rebase_replays_the_feature_work_onto_the_advanced_default_branch() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());

    // Feature work, committed on the feature branch.
    let feature_wt = root.join(".ivar/repos/api/checkout");
    std::fs::write(feature_wt.join("feat.txt"), "feature\n").unwrap();
    git(&feature_wt, &["add", "feat.txt"]);
    git(&feature_wt, &["commit", "-m", "feature work"]);
    // The default branch advances past the branch point.
    advance_main(&root);

    let report = rebase(&ctx, offline_input("checkout")).unwrap();

    assert!(report.is_clean());
    assert_eq!(report.value.repos.len(), 1);
    assert_eq!(report.value.repos[0].status, RebaseStatus::Rebased);
    // The worktree now carries both the feature work and the main work.
    assert!(fs::is_file(&feature_wt.join("feat.txt")).unwrap());
    assert!(
        fs::is_file(&feature_wt.join("README.md")).unwrap(),
        "rebase must leave the base branch's files in place"
    );
}

#[test]
fn rebase_skips_a_dirty_worktree_with_a_warning() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    let feature_wt = root.join(".ivar/repos/api/checkout");
    advance_main(&root);

    // Uncommitted work — untracked files count as dirty.
    std::fs::write(feature_wt.join("notes.md"), "mine\n").unwrap();

    let report = rebase(&ctx, rebase_input("checkout")).unwrap();

    assert_eq!(report.value.repos[0].status, RebaseStatus::Skipped);
    assert!(!report.is_clean());
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.code == "rebase.dirty")
    );
}

#[test]
fn rebase_aborts_on_a_conflict_and_leaves_the_worktree_untouched() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    let feature_wt = root.join(".ivar/repos/api/checkout");
    let main_wt = root.join(".ivar/repos/api/main");

    // Both branches edit the same file, so the replay cannot apply cleanly.
    std::fs::write(feature_wt.join("README.md"), "feature\n").unwrap();
    git(&feature_wt, &["add", "README.md"]);
    git(&feature_wt, &["commit", "-m", "feature edit"]);
    std::fs::write(main_wt.join("README.md"), "main\n").unwrap();
    git(&main_wt, &["add", "README.md"]);
    git(&main_wt, &["commit", "-m", "main edit"]);

    let report = rebase(&ctx, offline_input("checkout")).unwrap();

    assert_eq!(report.value.repos[0].status, RebaseStatus::Conflicted);
    assert!(!report.is_clean());
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.code == "rebase.conflicted")
    );
    // The abort restored the worktree: no rebase in progress, no unmerged
    // paths, and the branch's own committed content is back.
    let status = std::process::Command::new("git")
        .args(["-C", feature_wt.as_str(), "status", "--porcelain"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&status.stdout), "");
    assert_eq!(
        std::fs::read_to_string(feature_wt.join("README.md")).unwrap(),
        "feature\n"
    );
}

fn keep_input(name: &str) -> RebaseInput {
    RebaseInput {
        mode: RebaseMode::Run {
            keep_conflicts: true,
        },
        ..offline_input(name)
    }
}

fn mode_input(name: &str, mode: RebaseMode) -> RebaseInput {
    RebaseInput {
        mode,
        ..offline_input(name)
    }
}

fn head_sha(worktree: &Utf8PathBuf) -> String {
    let out = std::process::Command::new("git")
        .args(["-C", worktree.as_str(), "rev-parse", "HEAD"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Both branches edit `README.md`, so the replay of the feature commit stops.
fn conflicting_edits(root: &Utf8PathBuf) -> Utf8PathBuf {
    let feature_wt = root.join(".ivar/repos/api/checkout");
    let main_wt = root.join(".ivar/repos/api/main");
    std::fs::write(feature_wt.join("README.md"), "feature\n").unwrap();
    git(&feature_wt, &["add", "README.md"]);
    git(&feature_wt, &["commit", "-m", "feature edit"]);
    std::fs::write(main_wt.join("README.md"), "main\n").unwrap();
    git(&main_wt, &["add", "README.md"]);
    git(&main_wt, &["commit", "-m", "main edit"]);
    feature_wt
}

fn in_progress(worktree: &Utf8PathBuf) -> bool {
    crate::git::System.is_rebase_in_progress(worktree).unwrap()
}

fn porcelain(worktree: &Utf8PathBuf) -> String {
    let status = std::process::Command::new("git")
        .args(["-C", worktree.as_str(), "status", "--porcelain"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&status.stdout).into_owned()
}

fn resolve_readme(worktree: &Utf8PathBuf) {
    std::fs::write(worktree.join("README.md"), "resolved\n").unwrap();
    git(worktree, &["add", "README.md"]);
}

#[path = "rebase_conflicts.rs"]
mod conflicts;

#[path = "rebase_base.rs"]
mod base;
