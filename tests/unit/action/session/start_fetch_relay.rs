#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! The smart fetch at start, and the relay.

use super::*;

// -- smart fetch -----------------------------------------------------------

/// The fetch-and-fast-forward on session start is real, not just a report:
/// the default worktree catches up to a commit the origin gained after
/// sync, while the promoted repo's feature worktree is untouched.
#[test]
fn smart_fetch_advances_default_branches_and_never_touches_feature_worktrees() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let default_worktree = layout.repo_worktree(
        &RepoName::new("api").unwrap(),
        &BranchName::new("main").unwrap(),
    );
    let feature_worktree = layout.repo_worktree(&RepoName::new("api").unwrap(), &feature.branch);

    // The origin gains a commit after sync.
    let origin = root.parent().unwrap().join("origins").join("api");
    std::fs::write(origin.join("CHANGELOG.md"), "v1\n").unwrap();
    git(&origin, &["add", "CHANGELOG.md"]);
    git(&origin, &["commit", "-m", "v1"]);

    let report = start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: None,
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap();
    assert!(report.is_clean());

    assert_eq!(
        std::fs::read_to_string(default_worktree.join("CHANGELOG.md")).unwrap(),
        "v1\n",
        "smart fetch must fast-forward the default worktree"
    );
    assert!(
        !feature_worktree.join("CHANGELOG.md").exists(),
        "smart fetch must never touch a promoted repo's feature worktree"
    );
}

/// Best-effort: one repo whose refresh fails (no worktree) warns and the
/// session still starts.
#[test]
fn smart_fetch_warns_and_continues_when_a_repo_fails() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    // A second declared repo that was never synced: no worktree, so its
    // refresh fails — the session must still start.
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let mut repos = manifest.repos().to_vec();
    repos.push(Repo::new(
        RepoName::new("ghost").unwrap(),
        root.join("no-such-origin").as_str(),
        BranchName::new("main").unwrap(),
    ));
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        repos,
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();

    let report = start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: None,
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap();

    assert!(!report.is_clean());
    assert!(report.warnings.iter().any(|warning| {
        warning.subject == "ghost" && warning.code == "session.smart_fetch_failed"
    }));
    assert!(
        fs::is_dir(&report.value.view_dir).unwrap(),
        "one failed repo must not block session start"
    );
}

// -- relay -----------------------------------------------------------------

/// Relay: a new session on the same feature under a different provider,
/// sharing the feature's worktrees, with its own fresh conversation.
#[test]
fn relay_starts_a_new_session_with_a_different_provider() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());

    // The session to relay from: the hall's default provider, detached so
    // no provider binary is spawned.
    let first = start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: None,
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap()
    .value;

    let report = start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: Some("opencode".to_owned()),
            detached: true,
            relay: true,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap();
    assert!(report.is_clean());

    let relayed = &report.value;
    assert_ne!(
        relayed.session_id, first.session_id,
        "a relay is a new session, never a resume"
    );
    assert!(fs::is_dir(&relayed.view_dir).unwrap());

    // Reuses the same feature worktrees.
    let first_link = read_link_target(&first.view_dir.join("api"));
    let relayed_link = read_link_target(&relayed.view_dir.join("api"));
    assert_eq!(first_link, relayed_link);

    // Fresh conversation: the relayed session's record is its own.
    let state = SessionState::read(&relayed.view_dir).unwrap().unwrap();
    assert_eq!(state.provider(), Provider::OpenCode);
}

#[test]
fn relay_without_an_explicit_provider_is_blocked() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());

    let failure = start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: None,
            detached: true,
            relay: true,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.relay_needs_provider");
}

#[test]
fn relay_with_the_same_provider_as_the_previous_session_is_blocked() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: None, // claude-code, the hall default
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap();

    let failure = start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: Some("claude-code".to_owned()),
            detached: true,
            relay: true,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.relay_same_provider");
}

#[test]
fn relay_without_a_previous_session_is_blocked() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    // No session has ever been started on `checkout`.

    let failure = start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: Some("opencode".to_owned()),
            detached: true,
            relay: true,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.relay_no_previous");
}
