#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! Partial multi-repo integration, resuming after an interruption, and the parent lock.

use super::*;

// -- partial multi-repo resume ------------------------------------------------

/// A hall with two repos (api and web), both promoted into parent and child,
/// with a commit on the child and the plan approved.
fn seeded_two_repo_child_hall() -> (tempfile::TempDir, Utf8PathBuf) {
    crate::test_support::copied_hall("integrate:two-repo-child", || {
        build_seeded_two_repo_child_hall()
    })
}

fn build_seeded_two_repo_child_hall() -> (tempfile::TempDir, Utf8PathBuf) {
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
    for feature in ["parent", "child"] {
        for repo in ["api", "web"] {
            promote::promote(
                &ctx,
                PromoteInput {
                    feature: feature.to_owned(),
                    repo: repo.to_owned(),
                    base: None,
                },
            )
            .unwrap();
        }
    }
    // A commit on the child in both repos.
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
fn a_partial_two_repo_integration_is_resumable_and_never_atomic() {
    let (_guard, root) = seeded_two_repo_child_hall();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(&root);

    let report = integrate(&ctx, integrate_input("child")).unwrap();

    assert!(report.value.closed_integrated);
    assert_eq!(report.value.repos.len(), 2);
    assert!(
        report
            .value
            .repos
            .iter()
            .all(|repo| repo.status == RepoIntegrationStatus::Integrated)
    );

    // Every receipt is fresh and passing.
    let child = Feature::read(&layout, &FeatureName::new("child").unwrap())
        .unwrap()
        .unwrap();
    assert!(child.all_promotions_have_passing_receipts());
}

#[test]
fn a_failed_repo_is_resumable_while_a_successful_repo_stays_locked() {
    // web's child checks fail ("exit 1"), api's pass. The run integrates api
    // and leaves web failed — partial, not atomic.
    let (guard, root) = hall_root();
    let _ = guard;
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
            .with_checks(vec!["exit 1".to_owned()]),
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
        for repo in ["api", "web"] {
            promote::promote(
                &ctx,
                PromoteInput {
                    feature: feature.to_owned(),
                    repo: repo.to_owned(),
                    base: None,
                },
            )
            .unwrap();
        }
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

    let report = integrate(&ctx, integrate_input("child")).unwrap();

    // api integrated, web failed — and the child is NOT closed.
    assert!(!report.value.closed_integrated);
    let api_entry = report
        .value
        .repos
        .iter()
        .find(|entry| entry.repo.as_str() == "api")
        .unwrap();
    let web_entry = report
        .value
        .repos
        .iter()
        .find(|entry| entry.repo.as_str() == "web")
        .unwrap();
    assert_eq!(api_entry.status, RepoIntegrationStatus::Integrated);
    assert_eq!(web_entry.status, RepoIntegrationStatus::Failed);

    // api's receipt is persisted and locks its promotion; web has none.
    let child = Feature::read(&layout, &FeatureName::new("child").unwrap())
        .unwrap()
        .unwrap();
    assert!(child.promotion_has_successful_receipt(&RepoName::new("api").unwrap()));
    assert!(
        child.promotions[&RepoName::new("web").unwrap()]
            .integration_receipt
            .is_none()
    );

    // Repair web: rewrite the manifest so web's checks pass, then rerun —
    // api is reused byte-for-byte, web integrates, and the child closes.
    let mut value: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(layout.manifest()).unwrap()).unwrap();
    for repo in value["repos"].as_array_mut().unwrap() {
        if repo["name"] == "web" {
            repo["checks"] = serde_json::json!(["true"]);
        }
    }
    std::fs::write(layout.manifest(), serde_json::to_string(&value).unwrap()).unwrap();

    let api_before = crate::git::System
        .revision_commit(&layout.repo_bare(&RepoName::new("api").unwrap()), "parent")
        .unwrap();
    let report = integrate(&ctx, integrate_input("child")).unwrap();
    assert!(report.value.closed_integrated);
    let api_reused = report
        .value
        .repos
        .iter()
        .find(|entry| entry.repo.as_str() == "api")
        .unwrap();
    let web_integrated = report
        .value
        .repos
        .iter()
        .find(|entry| entry.repo.as_str() == "web")
        .unwrap();
    assert_eq!(api_reused.status, RepoIntegrationStatus::Reused);
    assert_eq!(web_integrated.status, RepoIntegrationStatus::Integrated);
    assert_eq!(
        crate::git::System
            .revision_commit(&layout.repo_bare(&RepoName::new("api").unwrap()), "parent")
            .unwrap(),
        api_before,
        "the successful repo A must stay byte-for-byte locked"
    );
}

// -- interrupted after the parent moved ---------------------------------------

#[test]
fn the_receipt_is_persisted_before_the_parent_checks_run() {
    // Only the parent worktree (branch `parent`) demands the receipt; the
    // child and the detached candidate pass.
    let (_guard, root) = seeded_child_hall(&[
        r#"test "$(git branch --show-current)" != parent || grep -q integration_receipt ../../../features/child/feature.json"#,
    ]);
    let ctx = Ctx::new(root);

    let report = integrate(&ctx, integrate_input("child")).unwrap();

    assert_eq!(
        report.value.repos[0].status,
        RepoIntegrationStatus::Integrated
    );
}

#[test]
fn an_integrate_interrupted_after_the_parent_moved_resumes_at_verification() {
    let (_guard, root) = seeded_child_hall(&["true"]);
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(&root);
    let bare = layout.repo_bare(&api());
    let parent_wt = layout.repo_worktree(&api(), &BranchName::new("parent").unwrap());
    git(&parent_wt, &["merge", "--squash", "child"]);
    git(
        &parent_wt,
        &["commit", "-m", "landed before the interruption"],
    );
    let moved = crate::git::System.revision_commit(&bare, "parent").unwrap();
    let child = Feature::read(&layout, &FeatureName::new("child").unwrap())
        .unwrap()
        .unwrap();
    let provisional = crate::domain::feature::IntegrationReceipt {
        source_sha: crate::git::System.revision_commit(&bare, "child").unwrap(),
        target_branch: BranchName::new("parent").unwrap(),
        result_sha: moved.clone(),
        via: IntegrationVia::Local,
        strategy: IntegrationStrategy::Squash,
        pr_url: None,
        verification: VerificationEvidence {
            command_fingerprint: verification::fingerprint(&["true".to_owned()]).unwrap(),
            child: Vec::new(),
            parent: vec![parent_checks_pending()],
            pr_checks: Vec::new(),
            verified_at: rfc3339_now(),
        },
    };
    persist_receipt(&layout, &child, &api(), provisional).unwrap();

    let report = integrate(&ctx, integrate_input("child")).unwrap();

    assert_eq!(report.value.repos[0].status, RepoIntegrationStatus::Reused);
    assert!(report.value.closed_integrated);
    assert_eq!(
        crate::git::System.revision_commit(&bare, "parent").unwrap(),
        moved,
        "no second merge"
    );
}

// -- the per-parent lock ------------------------------------------------------

/// A flock is released only when every fd sharing its open file description
/// closes; a child spawned by a concurrent test holds an inherited copy until
/// it execs, so release is awaited rather than assumed at `drop`.
fn wait_until_released(layout: &Layout, parent: &FeatureName) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while parent_integration_running(layout, parent) {
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    true
}

#[test]
fn the_parent_lock_is_visible_while_it_is_held() {
    let (_guard, root) = seeded_child_hall(&["true"]);
    let layout = Layout::at(&root);
    let parent = FeatureName::new("parent").unwrap();

    let lock = parent_integration_lock(&layout, &parent).unwrap();
    assert!(parent_integration_running(&layout, &parent));
    drop(lock);
    assert!(wait_until_released(&layout, &parent));
}

#[test]
fn the_parent_lock_survives_an_inherited_reference_until_it_closes() {
    let (_guard, root) = seeded_child_hall(&["true"]);
    let layout = Layout::at(&root);
    let parent = FeatureName::new("parent").unwrap();

    let lock = parent_integration_lock(&layout, &parent).unwrap();
    let inherited = lock.try_clone().unwrap();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        drop(inherited);
    });
    drop(lock);

    assert!(wait_until_released(&layout, &parent));
    releaser.join().unwrap();
}

#[test]
fn the_session_live_fix_points_at_the_parent_session() {
    let (_guard, root) = seeded_child_hall(&["true"]);
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(&root);
    fs::ensure_dir(
        &layout
            .feature_sessions_dir(&FeatureName::new("child").unwrap())
            .join("sess-1"),
    )
    .unwrap();

    let failure = integrate(&ctx, integrate_input("child")).unwrap_err();

    assert_eq!(failure.code, "integration.session_live");
    let fix = &failure.fix_actions[0].what;
    assert!(fix.contains("ivar feature execute finish child"), "{fix}");
    assert!(fix.contains("from the `parent` session"), "{fix}");
}
