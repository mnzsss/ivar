#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! Integration when the parent lacks a promotion, and while a session or run is live.

use super::*;

// -- parent promotion --------------------------------------------------------

/// A hall where the parent promotes only `web` and the child promotes
/// `api` + `web` — integrating the child must ask about `api`.
fn parent_missing_repo_hall() -> (tempfile::TempDir, Utf8PathBuf) {
    crate::test_support::copied_hall("integrate:parent-missing-repo", || {
        build_parent_missing_repo_hall()
    })
}

fn build_parent_missing_repo_hall() -> (tempfile::TempDir, Utf8PathBuf) {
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
    let layout = Layout::at(root.clone());
    let origins = root.parent().unwrap().join("origins");
    let api_origin = seeded_repo(&origins.join("api"), "main");
    let web_origin = seeded_repo(&origins.join("web"), "main");
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![
            Repo::new(
                RepoName::new("api").unwrap(),
                api_origin.as_str(),
                BranchName::new("main").unwrap(),
            )
            .with_checks(vec!["true".to_owned()]),
            Repo::new(
                RepoName::new("web").unwrap(),
                web_origin.as_str(),
                BranchName::new("main").unwrap(),
            )
            .with_checks(vec!["true".to_owned()]),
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
    // The parent promotes only web; the child promotes both, api from main.
    promote::promote(
        &ctx,
        PromoteInput {
            feature: "parent".to_owned(),
            repo: "web".to_owned(),
            base: None,
        },
    )
    .unwrap();
    for repo in ["api", "web"] {
        promote::promote(
            &ctx,
            PromoteInput {
                feature: "child".to_owned(),
                repo: repo.to_owned(),
                base: (repo == "api").then(|| "main".to_owned()),
            },
        )
        .unwrap();
    }
    for repo in ["api", "web"] {
        let wt = layout.repo_worktree(
            &RepoName::new(repo).unwrap(),
            &BranchName::new("child").unwrap(),
        );
        std::fs::write(wt.join("work.md"), "work\n").unwrap();
        git(&wt, &["add", "work.md"]);
        git(&wt, &["commit", "-m", "child work"]);
    }
    approve_plan(&ctx, "child");
    (guard, root)
}

#[test]
fn a_missing_parent_promotion_blocks_noninteractive_with_the_exact_command() {
    let (_guard, root) = parent_missing_repo_hall();
    let ctx = Ctx::new(root.clone());

    let failure = integrate(&ctx, integrate_input("child")).unwrap_err();
    assert_eq!(failure.code, "integration.parent_promotion_required");
    assert_eq!(
        failure.fix_actions[0].command.as_deref(),
        Some("ivar feature promote parent api")
    );
}

#[test]
fn a_confirmed_parent_promotion_promotes_and_proceeds() {
    let (_guard, root) = parent_missing_repo_hall();
    let mut ctx = Ctx::new(root.clone());
    ctx = ctx.with_confirm(crate::action::confirm::fixed(true));

    let report = integrate(&ctx, integrate_input("child")).unwrap();

    assert!(report.value.closed_integrated);
    // The parent now promotes api too, with a Ready worktree.
    let layout = Layout::at(&root);
    let parent = Feature::read(&layout, &FeatureName::new("parent").unwrap())
        .unwrap()
        .unwrap();
    assert_eq!(parent.worktree_state(&api()), Some(WorktreeState::Ready));
}

#[test]
fn a_declined_parent_promotion_blocks_without_mutation() {
    let (_guard, root) = parent_missing_repo_hall();
    let mut ctx = Ctx::new(root.clone());
    ctx = ctx.with_confirm(crate::action::confirm::fixed(false));

    let failure = integrate(&ctx, integrate_input("child")).unwrap_err();
    assert_eq!(failure.code, "integration.parent_promotion_required");

    // Nothing mutated: no receipt, parent still not promoting api.
    let layout = Layout::at(&root);
    let child = Feature::read(&layout, &FeatureName::new("child").unwrap())
        .unwrap()
        .unwrap();
    assert!(child.promotions[&api()].integration_receipt.is_none());
}

#[test]
fn a_later_repo_failing_preflight_leaves_no_promotion_from_an_earlier_one() {
    // `api` (alphabetically first) needs a parent promotion and the run is
    // confirming; `web` is already promoted into the parent but has a dirty
    // parent worktree and refuses. The whole run must refuse as a unit: the
    // preflight promise is "nothing is persisted, nothing is exposed" until
    // every repo has passed — so `api` must not end up promoted into the
    // parent just because it was preflighted before `web` failed.
    let (_guard, root) = parent_missing_repo_hall();
    let mut ctx = Ctx::new(root.clone());
    ctx = ctx.with_confirm(crate::action::confirm::fixed(true));
    let layout = Layout::at(&root);

    let web_parent_wt = layout.repo_worktree(
        &RepoName::new("web").unwrap(),
        &BranchName::new("parent").unwrap(),
    );
    std::fs::write(web_parent_wt.join("dirty.txt"), "oops\n").unwrap();

    let failure = integrate(&ctx, integrate_input("child")).unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
    let parent = Feature::read(&layout, &FeatureName::new("parent").unwrap())
        .unwrap()
        .unwrap();
    assert!(
        !parent.is_promoted(&api()),
        "the whole run refused; api must not have been promoted into the parent"
    );
}

// -- live sessions -----------------------------------------------------------

#[test]
fn a_live_session_blocks_the_first_successful_receipt() {
    let (guard, root) = seeded_child_hall(&["true"]);
    let _ = guard;
    let ctx = Ctx::new(root.clone());

    // A session view dir makes the child's session live.
    let layout = Layout::at(&root);
    fs::ensure_dir(
        &layout
            .feature_sessions_dir(&FeatureName::new("child").unwrap())
            .join("sess-1"),
    )
    .unwrap();

    let failure = integrate(&ctx, integrate_input("child")).unwrap_err();
    assert_eq!(failure.code, "integration.session_live");
    let child = Feature::read(&layout, &FeatureName::new("child").unwrap())
        .unwrap()
        .unwrap();
    assert!(child.promotions[&api()].integration_receipt.is_none());
}

#[test]
fn an_active_run_receipt_blocks_integration_and_preserves_parent_state() {
    let (_guard, root) = seeded_child_hall(&["true"]);
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(&root);
    let child = FeatureName::new("child").unwrap();

    let parent_before = crate::git::System
        .revision_commit(&layout.repo_bare(&api()), "parent")
        .unwrap();

    RunReceipt::start(
        RunId::new("00000000-0000-0000-0000-000000000001").unwrap(),
        child.clone(),
        "plans/child/plan.md",
        "fingerprint",
        RunBaseline::default(),
        SessionId::new("00000000-0000-0000-0000-000000000002").unwrap(),
        Provider::ClaudeCode,
        None,
        "2026-01-01T00:00:00Z",
    )
    .write(&layout)
    .unwrap();

    let failure = integrate(&ctx, integrate_input("child")).unwrap_err();
    assert_eq!(failure.code, "integration.run_active");

    let child_feature = Feature::read(&layout, &child).unwrap().unwrap();
    assert!(
        child_feature.promotions[&api()]
            .integration_receipt
            .is_none()
    );
    assert_eq!(
        crate::git::System
            .revision_commit(&layout.repo_bare(&api()), "parent")
            .unwrap(),
        parent_before,
        "parent branch must remain untouched when run receipt holds lock"
    );
}
