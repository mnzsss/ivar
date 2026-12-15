#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! The base view.

use super::*;

// -- base view -------------------------------------------------------------

/// A root feature with an explicit base views an unpromoted repo through
/// the base worktree, guarded read-only like a default worktree.
#[test]
fn materialise_links_an_unpromoted_repo_at_the_root_base_worktree() {
    let (_guard, root) = hall_with_based_feature("develop");
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let develop = add_develop_worktree(&layout);
    let name = FeatureName::new("release").unwrap();
    let feature = Feature::read(&layout, &name).unwrap().unwrap();
    let view_dir = layout.feature_session(&name, &new_session_id());

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    let target = read_link_target(&view_dir.join("api"));
    assert!(
        target.as_str().ends_with(".ivar/repos/api/develop"),
        "an unpromoted repo must link the root's base worktree: {target}"
    );
    assert_eq!(
        fs::unix_mode(&develop).unwrap().unwrap() & 0o222,
        0,
        "the base worktree must be guarded read-only"
    );
    unguard_worktrees(&root);
}

/// A declared base whose worktree was never cut (offline, or the branch is
/// absent) still opens the session on the default branch.
#[test]
fn materialise_falls_back_to_the_default_worktree_when_the_base_worktree_is_absent() {
    let (_guard, root) = hall_with_based_feature("develop");
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let name = FeatureName::new("release").unwrap();
    let feature = Feature::read(&layout, &name).unwrap().unwrap();
    let view_dir = layout.feature_session(&name, &new_session_id());

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    let target = read_link_target(&view_dir.join("api"));
    assert!(
        target.as_str().ends_with(".ivar/repos/api/main"),
        "without a base worktree the default worktree is linked: {target}"
    );
    unguard_worktrees(&root);
}

/// A subfeature sees the repo its parent promoted through the parent's
/// feature worktree, and materialisation never touches that worktree's
/// write bits (R-PARENT-RO).
#[test]
fn materialise_links_a_subfeature_to_its_parents_worktree_without_guarding_it() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    feature_create::create(
        &ctx,
        CreateInput {
            name: "checkout-ui".to_owned(),
            branch: None,
            base: None,
            parent: Some("checkout".to_owned()),
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let parent = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let parent_worktree = layout.repo_worktree(&RepoName::new("api").unwrap(), &parent.branch);
    let mode_before = fs::unix_mode(&parent_worktree).unwrap().unwrap();
    let child_name = FeatureName::new("checkout-ui").unwrap();
    let child = Feature::read(&layout, &child_name).unwrap().unwrap();
    let view_dir = layout.feature_session(&child_name, &new_session_id());

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&child),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    let target = read_link_target(&view_dir.join("api"));
    assert!(
        target.as_str().ends_with(".ivar/repos/api/checkout"),
        "a subfeature must link its parent's feature worktree: {target}"
    );
    let mode_after = fs::unix_mode(&parent_worktree).unwrap().unwrap();
    assert_eq!(
        mode_after, mode_before,
        "the parent's worktree mode must be untouched"
    );
    assert_ne!(
        mode_after & 0o200,
        0,
        "the parent keeps writing to its own worktree"
    );
    unguard_worktrees(&root);
}

/// Discovery sessions are not feature sessions: they keep the default
/// branch even when a base worktree exists in the hall (R-DISCOVERY).
#[test]
fn a_discovery_session_still_links_the_default_worktree_when_a_base_worktree_exists() {
    let (_guard, root) = hall_with_based_feature("develop");
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    add_develop_worktree(&layout);
    let view_dir = layout.discovery_session(&new_session_id());

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        None,
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    let target = read_link_target(&view_dir.join("api"));
    assert!(
        target.as_str().ends_with(".ivar/repos/api/main"),
        "a discovery session links the default worktree: {target}"
    );
    unguard_worktrees(&root);
}

/// `session start` cuts the root's base worktree from the bare and links
/// the unpromoted repo to it.
#[test]
fn session_start_cuts_the_base_worktree_and_links_it() {
    let (_guard, root) = hall_with_based_feature("develop");
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let develop = layout.repo_worktree(
        &RepoName::new("api").unwrap(),
        &BranchName::new("develop").unwrap(),
    );
    assert!(
        !fs::is_dir(&develop).unwrap(),
        "sync cuts only the default worktree"
    );

    let report = start(
        &ctx,
        StartInput {
            feature: Some("release".to_owned()),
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

    assert!(report.is_clean(), "warnings: {:?}", report.warnings);
    assert_eq!(
        std::fs::read_to_string(develop.join("DEVELOP.md")).unwrap(),
        "develop\n",
        "the base worktree must be checked out on develop"
    );
    let target = read_link_target(&report.value.view_dir.join("api"));
    assert!(
        target.as_str().ends_with(".ivar/repos/api/develop"),
        "the session must link the base worktree: {target}"
    );
    unguard_worktrees(&root);
}

/// A declared base the origin does not have warns and the session still
/// opens, on the default branch.
#[test]
fn session_start_warns_and_links_the_default_when_the_base_is_absent() {
    let (_guard, root) = hall_with_based_feature("nope");
    let ctx = Ctx::new(root.clone());

    let report = start(
        &ctx,
        StartInput {
            feature: Some("release".to_owned()),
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

    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.code == "session.base_absent" && warning.subject == "api"),
        "warnings: {:?}",
        report.warnings
    );
    let target = read_link_target(&report.value.view_dir.join("api"));
    assert!(
        target.as_str().ends_with(".ivar/repos/api/main"),
        "an absent base falls back to the default worktree: {target}"
    );
    unguard_worktrees(&root);
}

#[test]
fn a_t3_session_opens_a_thread_in_the_hall_project_even_without_a_tty() {
    let (_guard, root) = hall_with_promoted_feature();
    enable_t3_host(&root, Provider::ClaudeCode);
    let fake = FakeT3::install(&root);
    let _t3 = fake_t3_on_this_thread(&fake);

    let report = start(&Ctx::new(root), t3_input("checkout")).unwrap();
    let outcome = report.value;
    // <hall>/.ivar/features/checkout/sessions/<id>
    let hall = outcome.view_dir.ancestors().nth(5).unwrap();

    assert_eq!(outcome.provider, Provider::T3);
    assert!(outcome.opened_in_host);
    assert!(!outcome.detached);
    assert_eq!(
        fake.log(),
        format!("--version\n--version\napp {hall}\nthread start {hall} --title checkout\n")
    );
    assert_eq!(fake.projects(), vec![hall.to_string()]);
    assert!(
        fake.messages()
            .contains(&format!("Session path: {}\n", outcome.view_dir))
    );
    assert!(!fake.log().contains(&format!("app {}", outcome.view_dir)));
    assert!(outcome.view_dir.join(".claude/settings.json").exists());
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.code == "session.no_kernel_sandbox")
    );
    let state = SessionState::read(&outcome.view_dir).unwrap().unwrap();
    assert_eq!(state.provider(), Provider::T3);
}

#[test]
fn a_detached_t3_session_prints_the_hall_thread_commands_and_spawns_nothing() {
    let (_guard, root) = hall_with_promoted_feature();
    enable_t3_host(&root, Provider::ClaudeCode);
    let fake = FakeT3::install(&root);
    let _t3 = fake_t3_on_this_thread(&fake);

    let outcome = start(
        &Ctx::new(root),
        StartInput {
            detached: true,
            ..t3_input("checkout")
        },
    )
    .unwrap()
    .value;
    let hall = outcome.view_dir.ancestors().nth(5).unwrap();
    let hint = outcome.launch_command.unwrap();

    assert_eq!(fake.log(), "");
    assert!(hint.contains(&format!(" app '{hall}' && ")), "{hint}");
    assert!(
        hint.contains(&format!(" thread start --title 'checkout' -- '{hall}' ")),
        "{hint}"
    );
    assert!(
        !hint.contains(&format!("app {}", outcome.view_dir)),
        "{hint}"
    );
}

#[test]
fn a_failing_open_keeps_the_session_and_says_how_to_retry() {
    let (_guard, root) = hall_with_promoted_feature();
    enable_t3_host(&root, Provider::ClaudeCode);
    let fake = FakeT3::install(&root);
    let _t3 = crate::test_support::redirect_t3(fake_t3_command(&fake).env("T3_FAKE_FAIL", "1"));

    let report = start(&Ctx::new(root), t3_input("checkout")).unwrap();

    assert!(report.value.view_dir.exists());
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.code == "session.t3_open_failed")
        .expect("a failed `t3 app` is a warning");
    assert!(
        warning
            .what
            .contains("DesktopAppRequestFailedError: fake failure")
    );
    assert!(warning.what.contains("ivar session connect"));
}

#[test]
fn a_missing_t3_binary_fails_before_any_view_dir_exists() {
    let (_guard, root) = hall_with_promoted_feature();
    enable_t3_host(&root, Provider::ClaudeCode);
    let _gone =
        crate::test_support::redirect_t3(crate::infra::proc::Command::new("/nonexistent/t3"));

    let failure = start(&Ctx::new(root.clone()), t3_input("checkout")).unwrap_err();

    assert_eq!(failure.code, "t3.binary_missing");
    let layout = Layout::at(root);
    assert!(
        crate::action::session::lookup::list_all(&layout)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn an_outdated_t3_fails_before_any_view_dir_exists() {
    let (_guard, root) = hall_with_promoted_feature();
    enable_t3_host(&root, Provider::ClaudeCode);
    let fake = FakeT3::install(&root);
    let _t3 =
        crate::test_support::redirect_t3(fake_t3_command(&fake).env("T3_FAKE_VERSION", "0.0.45"));

    let failure = start(&Ctx::new(root.clone()), t3_input("checkout")).unwrap_err();

    assert_eq!(failure.code, "t3.version_unsupported");
    let layout = Layout::at(root);
    assert!(
        crate::action::session::lookup::list_all(&layout)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_detached_t3_start_opens_nothing_and_reports_the_t3_command() {
    let (_guard, root) = hall_with_promoted_feature();
    enable_t3_host(&root, Provider::ClaudeCode);
    let fake = FakeT3::install(&root);
    let _t3 = fake_t3_on_this_thread(&fake);
    let mut input = t3_input("checkout");
    input.detached = true;

    let outcome = start(&Ctx::new(root), input).unwrap().value;

    assert!(outcome.detached);
    assert!(!outcome.opened_in_host);
    assert_eq!(fake.log(), "");
    let hint = outcome.launch_command.unwrap();
    assert!(hint.starts_with(&format!("{} app '", crate::providers::t3::host::program())));
    assert!(!hint.contains(&format!("app {}", outcome.view_dir)));
}

#[test]
fn t3_refuses_resume_and_prompt_before_creating_anything() {
    let (_guard, root) = hall_with_promoted_feature();
    enable_t3_host(&root, Provider::ClaudeCode);
    let mut resume = t3_input("checkout");
    resume.resume = true;
    let mut prompt = t3_input("checkout");
    prompt.prompt = Some("hello".to_owned());

    assert_eq!(
        start(&Ctx::new(root.clone()), resume).unwrap_err().code,
        "harness.no_resume"
    );
    assert_eq!(
        start(&Ctx::new(root), prompt).unwrap_err().code,
        "harness.no_initial_prompt"
    );
}
