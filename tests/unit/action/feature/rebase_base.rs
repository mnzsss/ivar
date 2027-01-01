#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! The base a rebase replays onto, its surfaces, the remote tip and the repos it selects.

use super::*;

#[test]
fn rebase_is_rejected_for_a_missing_feature() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root);

    let failure = rebase(&ctx, rebase_input("ghost")).unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
    assert_eq!(failure.code, "feature.not_found");
}

/// The declared base — not the repo's `default_branch` — is what a rebase
/// replays onto. Work that landed only on `main` must not appear.
#[test]
fn rebase_replays_onto_the_declared_base_not_the_default_branch() {
    let (_guard, root) = hall_with_promoted_feature_based_on(Some("develop"));
    let ctx = Ctx::new(root.clone());
    advance_main(&root);

    let report = rebase(&ctx, rebase_input("checkout")).unwrap();

    assert!(report.is_clean());
    assert_eq!(report.value.repos[0].status, RebaseStatus::Rebased);
    let feature_wt = root.join(".ivar/repos/api/checkout");
    assert!(
        fs::is_file(&feature_wt.join("develop-only.txt")).unwrap(),
        "the branch's own develop-derived content must survive"
    );
}

/// Record the new base in both cases. Keep the old base's commits only if
/// its refs are gone and the operation falls back to a plain rebase.
#[test]
fn rebase_onto_collapses_the_base_and_rebases_onto_the_new_target() {
    check_rebase_onto_collapses_the_base(false);
    check_rebase_onto_collapses_the_base(true);
}

fn check_rebase_onto_collapses_the_base(old_base_missing: bool) {
    let (_guard, root) = hall_with_promoted_feature_based_on(Some("develop"));
    let ctx = Ctx::new(root.clone());
    advance_main(&root);
    if old_base_missing {
        git(&origin_of(&root, "api"), &["branch", "-D", "develop"]);
        let bare = root.join(".ivar/repos/api/.bare");
        git(&bare, &["branch", "-D", "develop"]);
        git(&bare, &["update-ref", "-d", "refs/remotes/origin/develop"]);
    }

    let report = rebase(
        &ctx,
        RebaseInput {
            name: "checkout".to_owned(),
            onto: Some("main".to_owned()),
            repos: Vec::new(),
            offline: true,
            mode: RebaseMode::default(),
        },
    )
    .unwrap();

    assert!(report.is_clean());
    assert_eq!(report.value.repos[0].status, RebaseStatus::Rebased);
    let feature_wt = root.join(".ivar/repos/api/checkout");
    assert_eq!(
        fs::is_file(&feature_wt.join("develop-only.txt")).unwrap(),
        old_base_missing,
    );
    let history = std::process::Command::new("git")
        .args(["-C", feature_wt.as_str(), "log", "--format=%s"])
        .output()
        .unwrap();
    assert!(
        String::from_utf8_lossy(&history.stdout).contains("main work"),
        "rebased onto `main`, so its commit must be in the branch's history"
    );

    let feature = Feature::read(&Layout::at(root), &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(
        feature.promotions[&RepoName::new("api").unwrap()].base,
        Some(BranchName::new("main").unwrap())
    );
}

#[test]
fn rebase_onto_replays_only_the_child_after_a_parent_squash_merge() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    let parent = commit_feature_work(&root);
    std::fs::write(parent.join("feat.txt"), "updated parent work\n").unwrap();
    git(&parent, &["commit", "-am", "update parent work"]);
    let child = create_and_promote(&ctx, &root, "child", Some("checkout"));
    std::fs::write(child.join("child.txt"), "child work\n").unwrap();
    git(&child, &["add", "child.txt"]);
    git(&child, &["commit", "-m", "child work"]);

    let origin = origin_of(&root, "api");
    git(
        &origin,
        &["fetch", parent.as_str(), "checkout:refs/heads/checkout"],
    );
    git(&origin, &["merge", "--squash", "checkout"]);
    git(&origin, &["commit", "-m", "squashed parent work"]);
    git(&origin, &["branch", "-D", "checkout"]);

    let report = rebase(
        &ctx,
        RebaseInput {
            onto: Some("main".to_owned()),
            ..rebase_input("child")
        },
    )
    .unwrap();

    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(report.value.repos[0].status, RebaseStatus::Rebased);
    assert_eq!(report.value.repos[0].base_source, Some(BaseSource::Remote));
    let log = std::process::Command::new("git")
        .current_dir(&child)
        .args(["log", "--format=%s", "refs/remotes/origin/main..HEAD"])
        .output()
        .unwrap();
    assert!(log.status.success());
    assert_eq!(String::from_utf8(log.stdout).unwrap().trim(), "child work");
    assert!(log_subjects(&child).contains("squashed parent work"));
}

#[test]
fn rebase_onto_an_older_release_leaves_main_only_files_behind() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    let main = root.join(".ivar/repos/api/main");
    git(&main, &["branch", "release"]);
    std::fs::write(main.join("main-only.txt"), "main work\n").unwrap();
    git(&main, &["add", "main-only.txt"]);
    git(&main, &["commit", "-m", "main work"]);
    let feature = create_and_promote(&ctx, &root, "backport", None);
    assert!(fs::is_file(&feature.join("main-only.txt")).unwrap());
    std::fs::write(feature.join("backport.txt"), "backport work\n").unwrap();
    git(&feature, &["add", "backport.txt"]);
    git(&feature, &["commit", "-m", "backport work"]);

    let report = rebase(
        &ctx,
        RebaseInput {
            onto: Some("release".to_owned()),
            ..offline_input("backport")
        },
    )
    .unwrap();

    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(report.value.repos[0].status, RebaseStatus::Rebased);
    assert!(!fs::is_file(&feature.join("main-only.txt")).unwrap());
    assert!(fs::is_file(&feature.join("backport.txt")).unwrap());
}

fn create_and_promote(
    ctx: &Ctx,
    root: &Utf8PathBuf,
    name: &str,
    parent: Option<&str>,
) -> Utf8PathBuf {
    create_action(
        ctx,
        CreateInput {
            name: name.to_owned(),
            branch: None,
            base: None,
            parent: parent.map(str::to_owned),
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    promote::promote(
        ctx,
        PromoteInput {
            feature: name.to_owned(),
            repo: "api".to_owned(),
            base: None,
        },
    )
    .unwrap();
    root.join(".ivar/repos/api").join(name)
}

/// A repo `--onto` could not actually rebase keeps its old declared base —
/// recording a target its worktree was never moved onto would leave the
/// next rebase or delivery trusting a base the worktree does not agree with.
#[test]
fn rebase_onto_does_not_collapse_the_base_for_a_repo_it_could_not_rebase() {
    let (_guard, root) = hall_with_promoted_feature_based_on(Some("develop"));
    let ctx = Ctx::new(root.clone());
    advance_main(&root);
    let feature_wt = root.join(".ivar/repos/api/checkout");
    // Uncommitted work — the repo must be skipped, not rebased.
    std::fs::write(feature_wt.join("notes.md"), "mine\n").unwrap();

    let report = rebase(
        &ctx,
        RebaseInput {
            name: "checkout".to_owned(),
            onto: Some("main".to_owned()),
            repos: Vec::new(),
            offline: true,
            mode: RebaseMode::default(),
        },
    )
    .unwrap();

    assert_eq!(report.value.repos[0].status, RebaseStatus::Skipped);
    assert!(!report.is_clean());

    let feature = Feature::read(&Layout::at(root), &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(
        feature.promotions[&RepoName::new("api").unwrap()].base,
        Some(BranchName::new("develop").unwrap()),
        "the declared base must stay `develop` — the worktree was never rebased onto `main`"
    );
}

#[test]
fn the_human_surface_lists_per_repo_status_and_base() {
    let outcome = RebaseOutcome {
        root: Utf8PathBuf::from("/hall"),
        feature: FeatureName::new("checkout").unwrap(),
        branch: "checkout".to_owned(),
        repos: vec![
            RepoRebase {
                repo: RepoName::new("api").unwrap(),
                status: RebaseStatus::Rebased,
                onto: Some(BranchName::new("main").unwrap()),
                base_source: Some(BaseSource::Remote),
                conflicted_files: Vec::new(),
                in_progress: false,
            },
            RepoRebase {
                repo: RepoName::new("cli").unwrap(),
                status: RebaseStatus::Conflicted,
                onto: Some(BranchName::new("develop").unwrap()),
                base_source: Some(BaseSource::Local),
                conflicted_files: Vec::new(),
                in_progress: false,
            },
            RepoRebase {
                repo: RepoName::new("web").unwrap(),
                status: RebaseStatus::Skipped,
                onto: Some(BranchName::new("main").unwrap()),
                base_source: None,
                conflicted_files: Vec::new(),
                in_progress: false,
            },
        ],
    };

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();

    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Rebased feature `checkout` (branch: checkout) in /hall:\n\
         \x20 api  rebased  onto main (remote)\n\
         \x20 cli  conflicted  onto develop (local)\n\
         \x20 web  skipped\n"
    );
}

#[test]
fn the_json_surface_carries_onto_and_base_source() {
    let repo = RepoRebase {
        repo: RepoName::new("api").unwrap(),
        status: RebaseStatus::Rebased,
        onto: Some(BranchName::new("main").unwrap()),
        base_source: Some(BaseSource::Remote),
        conflicted_files: Vec::new(),
        in_progress: false,
    };
    let json = serde_json::to_value(&repo).unwrap();
    assert_eq!(json["onto"], "main");
    assert_eq!(json["base_source"], "remote");
}

/// Issue #156: the hall's local `main` is behind the remote. The rebase
/// lands on the remote tip — the one `deliver` checks — and leaves the
/// local `main` alone.
#[test]
fn rebase_replays_onto_the_remote_tip_when_the_local_base_is_behind() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    let feature_wt = commit_feature_work(&root);
    advance_origin_main(&root);

    let report = rebase(&ctx, rebase_input("checkout")).unwrap();

    assert!(report.is_clean(), "{:?}", report.warnings);
    let repo = &report.value.repos[0];
    assert_eq!(repo.status, RebaseStatus::Rebased);
    assert_eq!(repo.onto, Some(BranchName::new("main").unwrap()));
    assert_eq!(repo.base_source, Some(BaseSource::Remote));
    let history = log_subjects(&feature_wt);
    assert!(history.contains("origin work"), "{history}");
    assert!(history.contains("feature work"), "{history}");
    assert!(
        !log_subjects(&root.join(".ivar/repos/api/main")).contains("origin work"),
        "rebase must not move the local default branch"
    );
}

/// A base the remote does not carry — an unpublished parent branch — is
/// rebased onto locally, silently: that is the expected case.
#[test]
fn rebase_uses_the_local_base_without_a_warning_when_the_remote_lacks_it() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    let feature_wt = commit_feature_work(&root);
    advance_main(&root);
    git(
        &root.join(".ivar/repos/api/.bare"),
        &["branch", "local-only", "main"],
    );

    let report = rebase(
        &ctx,
        RebaseInput {
            onto: Some("local-only".to_owned()),
            ..rebase_input("checkout")
        },
    )
    .unwrap();

    assert!(report.is_clean(), "{:?}", report.warnings);
    let repo = &report.value.repos[0];
    assert_eq!(repo.status, RebaseStatus::Rebased);
    assert_eq!(repo.onto, Some(BranchName::new("local-only").unwrap()));
    assert_eq!(repo.base_source, Some(BaseSource::Local));
    assert!(log_subjects(&feature_wt).contains("main work"));
}

/// The remote does not answer: the local base is used, and the report
/// says so, so a stale base is never silent.
#[test]
fn rebase_falls_back_to_the_local_base_with_a_warning_when_the_remote_is_unreachable() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    let feature_wt = commit_feature_work(&root);
    advance_main(&root);
    let origin = origin_of(&root, "api");
    std::fs::rename(&origin, origin.with_extension("gone")).unwrap();

    let report = rebase(&ctx, rebase_input("checkout")).unwrap();

    let repo = &report.value.repos[0];
    assert_eq!(repo.status, RebaseStatus::Rebased);
    assert_eq!(repo.base_source, Some(BaseSource::Local));
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == "rebase.remote_unreachable" && w.subject == "api"),
        "{:?}",
        report.warnings
    );
    assert!(log_subjects(&feature_wt).contains("main work"));
}

/// `--offline` never asks the remote: an unreachable origin raises no
/// warning, and a remote that moved ahead is not followed.
#[test]
fn rebase_offline_makes_no_network_call_and_ignores_the_remote() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    let feature_wt = commit_feature_work(&root);
    advance_origin_main(&root);
    let origin = origin_of(&root, "api");
    std::fs::rename(&origin, origin.with_extension("gone")).unwrap();

    let report = rebase(&ctx, offline_input("checkout")).unwrap();

    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(report.value.repos[0].base_source, Some(BaseSource::Local));
    assert!(!log_subjects(&feature_wt).contains("origin work"));
}

/// `--repo` limits the preflight and the batch: a locked, unselected repo
/// no longer blocks, and only the selected repo is reported.
#[test]
fn rebase_with_repo_only_checks_and_touches_the_selected_repos() {
    let (_guard, root) = hall_with_promoted_repos(&["api", "web"]);
    let ctx = Ctx::new(root.clone());
    lock_promotion(&root, "web");

    let blocked = rebase(&ctx, offline_input("checkout")).unwrap_err();
    assert_eq!(blocked.code, "feature.promotion_integration_immutable");

    let report = rebase(
        &ctx,
        RebaseInput {
            repos: vec!["api".to_owned(), "api".to_owned()],
            ..offline_input("checkout")
        },
    )
    .unwrap();

    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(report.value.repos.len(), 1, "duplicates collapse to one");
    assert_eq!(report.value.repos[0].repo, RepoName::new("api").unwrap());
}

/// A `--repo` that is not promoted is refused before anything moves.
#[test]
fn rebase_rejects_a_repo_that_is_not_promoted_before_touching_anything() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    let feature_wt = commit_feature_work(&root);
    advance_origin_main(&root);
    let before = head_of(&feature_wt);

    let failure = rebase(
        &ctx,
        RebaseInput {
            repos: vec!["api".to_owned(), "ghost".to_owned()],
            ..rebase_input("checkout")
        },
    )
    .unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
    assert_eq!(failure.code, "feature.not_promoted");
    assert!(failure.what.contains("ghost"));
    assert_eq!(head_of(&feature_wt), before, "no repo may be rebased");
}
