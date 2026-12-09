#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::action::feature::create::{self as feature_create, CreateInput};
use crate::action::feature::promote::{self as feature_promote, PromoteInput};
use crate::action::hall::{self, InitInput};
use crate::action::plan::create::{self as plan_create, CreateInput as PlanCreateInput};
use crate::domain::name::{BranchName, HallName, RepoName};
use crate::domain::provider::Provider;
use crate::store::manifest::{Manifest, Providers, Repo};
use crate::test_support::{git, hall_root, seeded_repo};

const DISCOVERY_ID: &str = "2c6e6f1e-2d8a-4b3a-9c2a-6a7f6f9a1b2c";
const STARTED_AT: &str = "2026-01-01T00:00:00.000000000Z";

/// A hall with `api` promoted into `checkout`, and a discovery session
/// whose view dir materialises every repo read-only.
fn hall_with_discovery_session() -> (tempfile::TempDir, Utf8PathBuf) {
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

    let origins = root.parent().unwrap().join("origins");
    let api_origin = seeded_repo(&origins.join("api"), "main");
    let web_origin = seeded_repo(&origins.join("web"), "main");
    let layout = Layout::at(root.clone());
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![
            Repo::new(
                RepoName::new("api").unwrap(),
                api_origin.as_str(),
                BranchName::new("main").unwrap(),
            ),
            Repo::new(
                RepoName::new("web").unwrap(),
                web_origin.as_str(),
                BranchName::new("main").unwrap(),
            ),
        ],
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();

    feature_create::create(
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
    feature_promote::promote(
        &ctx,
        PromoteInput {
            feature: "checkout".to_owned(),
            repo: "api".to_owned(),
            base: None,
        },
    )
    .unwrap();

    (guard, root)
}

/// Materialise a discovery view dir with a session record, as a session
/// created outside ivar (or before session records existed) would leave.
fn discovery_view_dir(layout: &Layout) -> Utf8PathBuf {
    let session_id = SessionId::new(DISCOVERY_ID).unwrap();
    let view_dir = layout.discovery_session(&session_id);
    let manifest = Manifest::read(layout).unwrap().unwrap();
    crate::action::session::view::materialise(
        layout,
        &manifest,
        None,
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();
    let state = SessionState::new(Provider::ClaudeCode, STARTED_AT);
    state.write(&view_dir).unwrap();
    view_dir
}

/// Undo the read-only guards materialisation applied, so the TempDir can
/// clean up after the test.
fn unguard_worktrees(root: &camino::Utf8Path) {
    let repos = root.join(".ivar/repos");
    if !fs::is_dir(&repos).unwrap() {
        return;
    }
    for repo in fs::read_dir(&repos).unwrap() {
        for worktree in fs::read_dir(&repo).unwrap() {
            let _ = fs::restore_write_bits(&worktree);
        }
    }
}

/// Start a detached discovery session and return its id.
fn start_discovery_session(ctx: &Ctx) -> String {
    crate::action::session::start::start(
        ctx,
        crate::action::session::start::StartInput {
            feature: None,
            resume: false,
            provider: None,
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
        },
    )
    .unwrap()
    .value
    .session_id
}

/// Record `session` on `name`'s discovery doc without adding prose.
fn record_session_on_doc(ctx: &Ctx, name: &str, session: &str) {
    crate::action::discovery::amend::amend(
        ctx,
        crate::action::discovery::amend::AmendInput {
            name: name.to_owned(),
            content: String::new(),
            merge: false,
            expected_hash: None,
            session_id: Some(session.to_owned()),
        },
    )
    .unwrap();
}

/// Create a discovery doc and record `session` on it.
fn associate_discovery(ctx: &Ctx, name: &str, session: &str) {
    crate::action::discovery::create::create(
        ctx,
        crate::action::discovery::create::CreateInput {
            name: name.to_owned(),
            title: None,
        },
    )
    .unwrap();
    record_session_on_doc(ctx, name, session);
}

fn feature_name() -> FeatureName {
    FeatureName::new("checkout").unwrap()
}

#[test]
fn convert_moves_the_view_dir_and_rebuilds_symlinks() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let old_dir = discovery_view_dir(&layout);
    assert!(fs::is_dir(&old_dir).unwrap());
    associate_discovery(&ctx, "checkout", DISCOVERY_ID);

    let report = convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap();

    let session_id = SessionId::new(DISCOVERY_ID).unwrap();
    let new_dir = layout.feature_session(&feature_name(), &session_id);
    assert_eq!(report.value.view_dir, new_dir);
    assert!(
        !fs::is_dir(&old_dir).unwrap(),
        "the discovery view dir must move"
    );
    assert!(fs::is_dir(&new_dir).unwrap());

    // Symlinks rebuilt for the target feature: api → feature worktree,
    // web → read-only default worktree.
    let api_target = match fs::read_symlink(&new_dir.join("api")).unwrap() {
        fs::SymlinkTarget::Target(path) => path,
        other => panic!("expected a symlink, got {other:?}"),
    };
    assert!(
        api_target.as_str().contains(".ivar/repos/api/checkout"),
        "api must point at the feature worktree: {api_target}"
    );
    let web_target = match fs::read_symlink(&new_dir.join("web")).unwrap() {
        fs::SymlinkTarget::Target(path) => path,
        other => panic!("expected a symlink, got {other:?}"),
    };
    assert!(
        web_target.as_str().contains(".ivar/repos/web/main"),
        "web must point at the read-only default worktree: {web_target}"
    );

    // The transition marker is gone.
    assert!(!fs::exists(&transition_path(&layout, &feature_name())).unwrap());
    unguard_worktrees(&root);
}
#[test]
fn conversion_from_moved_discovery_cwd_marks_doc_converted() {
    let (_guard, root) = hall_with_discovery_session();
    let layout = Layout::at(root.clone());
    let old_dir = discovery_view_dir(&layout);
    let ctx = Ctx::new(old_dir.clone());
    associate_discovery(&ctx, "checkout", DISCOVERY_ID);

    let report = convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap();
    let doc_path = layout.discovery_doc(&feature_name());
    let doc = crate::store::discovery::parse(&fs::read_text(&doc_path).unwrap().unwrap());
    assert!(
        report.warnings.is_empty(),
        "conversion must not warn after moving cwd"
    );
    assert_eq!(
        doc.frontmatter.status,
        crate::domain::discovery::DiscoveryStatus::Converted
    );
    assert!(!fs::exists(&old_dir).unwrap());
    let new_dir = layout.feature_session(&feature_name(), &SessionId::new(DISCOVERY_ID).unwrap());
    assert_eq!(
        SessionState::read(&new_dir)
            .unwrap()
            .unwrap()
            .feature()
            .unwrap(),
        &feature_name()
    );
    unguard_worktrees(&root);
}

/// Conversion binds the discovery session to the feature, and the rematerialised
/// View Dir gains what a feature session carries: the bootstrap instructions,
/// with no `plans/` or `work` projected.
#[test]
fn convert_writes_bootstrap_instructions_and_projects_no_plans_or_work() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    plan_create::create(
        &ctx,
        PlanCreateInput {
            feature: "checkout".to_owned(),
            artifacts: Vec::new(),
        },
    )
    .unwrap();
    associate_discovery(&ctx, "checkout", DISCOVERY_ID);

    let old_dir = discovery_view_dir(&layout);
    assert_eq!(
        fs::read_symlink(&old_dir.join("plans")).unwrap(),
        fs::SymlinkTarget::Absent,
        "a discovery session carries no plan projection"
    );
    assert_eq!(
        fs::read_symlink(&old_dir.join("work")).unwrap(),
        fs::SymlinkTarget::Absent,
        "a discovery session carries no work projection"
    );
    let discovery_instructions = fs::read_text(&old_dir.join("CLAUDE.md")).unwrap().unwrap();
    assert!(
        !discovery_instructions.contains("ivar session — feature"),
        "a discovery session carries no bootstrap instructions"
    );
    assert_eq!(
        discovery_instructions,
        fs::read_text(&root.join("HALL.md")).unwrap().unwrap(),
        "a discovery session's instruction file is the canonical content"
    );

    convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap();

    let session_id = SessionId::new(DISCOVERY_ID).unwrap();
    let new_dir = layout.feature_session(&feature_name(), &session_id);
    assert!(
        !fs::exists(&new_dir.join("plans")).unwrap(),
        "the converted view dir must not project plans/"
    );
    assert!(
        !fs::exists(&new_dir.join("work")).unwrap(),
        "the converted view dir must not project work"
    );
    let instructions = fs::read_text(&new_dir.join("CLAUDE.md")).unwrap().unwrap();
    assert!(
        instructions.contains("ivar session — feature `checkout`"),
        "the converted view dir must carry the bootstrap instructions: {instructions}"
    );
    unguard_worktrees(&root);
}

/// Conversion preserves the session id, provider, and original
/// `started_at` — the state file moves with the directory, unchanged
/// except for the binding.
#[test]
fn convert_preserves_session_id_provider_and_started_at() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    discovery_view_dir(&layout);
    associate_discovery(&ctx, "checkout", DISCOVERY_ID);

    let report = convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap();

    assert_eq!(report.value.session_id, DISCOVERY_ID);
    let session_id = SessionId::new(DISCOVERY_ID).unwrap();
    let state = SessionState::read(&layout.feature_session(&feature_name(), &session_id))
        .unwrap()
        .unwrap();
    assert_eq!(state.provider(), Provider::ClaudeCode);
    assert_eq!(state.started_at(), STARTED_AT);
    assert_eq!(state.feature().unwrap().as_str(), "checkout");
    assert!(state.feature_bound_at().is_some());
    unguard_worktrees(&root);
}

/// Conversion is one-way: converting an already-converted session is
/// refused.
#[test]
fn convert_refuses_an_already_converted_session() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    discovery_view_dir(&layout);
    associate_discovery(&ctx, "checkout", DISCOVERY_ID);
    convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap();

    let failure = convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.convert_already_bound");
    unguard_worktrees(&root);
}

/// Converting a session that is already a feature session (started
/// directly on a feature) is refused the same way.
#[test]
fn convert_refuses_a_feature_session() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    discovery_view_dir(&layout);

    // A feature session: view dir under the feature + bound state.
    let feature_session_id = SessionId::new("3d7f7f2e-3e9b-4c4a-8d3b-7b8f8f0a2c3d").unwrap();
    let feature_dir = layout.feature_session(&feature_name(), &feature_session_id);
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let feature = Feature::read(&layout, &feature_name()).unwrap().unwrap();
    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &feature_dir,
    )
    .unwrap();
    let mut state = SessionState::new(Provider::ClaudeCode, STARTED_AT);
    state.bind(feature_name(), STARTED_AT);
    state.write(&feature_dir).unwrap();

    let failure = convert(
        &ctx,
        &ConvertInput {
            session_id: "3d7f7f2e".to_owned(),
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.convert_already_bound");
    unguard_worktrees(&root);
}

/// D9: conversion promotes the name the session already has. The session
/// is found through the discovery doc that lists it.
#[test]
fn convert_promotes_the_sessions_own_name_creating_the_feature() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());

    crate::action::discovery::create::create(
        &ctx,
        crate::action::discovery::create::CreateInput {
            name: "checkout-refactor".to_owned(),
            title: None,
        },
    )
    .unwrap();

    let session = start_discovery_session(&ctx);
    crate::action::discovery::amend::amend(
        &ctx,
        crate::action::discovery::amend::AmendInput {
            name: "checkout-refactor".to_owned(),
            content: "Found the seam.".to_owned(),
            merge: false,
            expected_hash: None,
            session_id: Some(session.clone()),
        },
    )
    .unwrap();

    let name = FeatureName::new("checkout-refactor").unwrap();
    assert!(
        Feature::read(&layout, &name).unwrap().is_none(),
        "the feature must not exist before conversion"
    );

    let outcome = convert(
        &ctx,
        &ConvertInput {
            session_id: session.clone(),
        },
    )
    .unwrap()
    .value;

    assert_eq!(outcome.feature, name, "nothing is renamed");
    assert!(
        Feature::read(&layout, &name).unwrap().is_some(),
        "conversion creates the feature it promotes"
    );

    let doc = crate::store::discovery::parse(
        &fs::read_text(&layout.discovery_doc(&name))
            .unwrap()
            .unwrap(),
    );
    assert_eq!(
        doc.frontmatter.status,
        crate::domain::discovery::DiscoveryStatus::Converted
    );
    assert!(doc.frontmatter.sessions.contains(&session));
    assert!(doc.body.contains("Found the seam."), "the prose survives");
    unguard_worktrees(&root);
}

/// An existing feature is bound, not recreated — `feature create` before
/// `discovery create` is the reverse order D3 allows.
#[test]
fn convert_binds_an_existing_feature_of_the_same_name() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());

    crate::action::feature::create::create(
        &ctx,
        crate::action::feature::create::CreateInput {
            name: "checkout-refactor".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();

    let session = start_discovery_session(&ctx);
    associate_discovery(&ctx, "checkout-refactor", &session);

    let outcome = convert(
        &ctx,
        &ConvertInput {
            session_id: session,
        },
    )
    .unwrap()
    .value;

    assert_eq!(
        outcome.feature,
        FeatureName::new("checkout-refactor").unwrap()
    );
    unguard_worktrees(&root);
}

/// The transition marker prevents double-conversion: once it exists, a
/// retry resumes the recorded conversion instead of starting a fresh one
/// (the marker wins over the request, exactly as bifrost does).
#[test]
fn an_interrupted_conversion_resumes_on_retry() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let old_dir = discovery_view_dir(&layout);

    // Create a discovery doc and record the session on it.
    associate_discovery(&ctx, "checkout", DISCOVERY_ID);

    // Simulate a run interrupted after the move but before the state
    // update: the view dir is already in the feature tree, and the marker
    // says so.
    let session_id = SessionId::new(DISCOVERY_ID).unwrap();
    let dest = layout.feature_session(&feature_name(), &session_id);
    let Some(parent) = dest.parent() else {
        panic!("no parent");
    };
    fs::ensure_dir(parent).unwrap();
    fs::rename(&old_dir, &dest).unwrap();
    let transition = Transition {
        session_id: session_id.clone(),
        source: old_dir.clone(),
        feature: feature_name(),
        step: Step::MoveSession,
    };
    write_transition(&layout, &feature_name(), &transition).unwrap();

    // Retry: resumes, completing the move bookkeeping, the state bind,
    // and the re-materialisation.
    let report = convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap();

    assert_eq!(report.value.session_id, DISCOVERY_ID);
    assert!(fs::is_dir(&dest).unwrap());
    let state = SessionState::read(&dest).unwrap().unwrap();
    assert_eq!(state.provider(), Provider::ClaudeCode);
    assert_eq!(state.started_at(), STARTED_AT);
    assert_eq!(state.feature().unwrap().as_str(), "checkout");
    assert!(!fs::exists(&transition_path(&layout, &feature_name())).unwrap());
    let doc =
        crate::action::discovery::load(&layout, &FeatureName::new("checkout").unwrap()).unwrap();
    assert_eq!(
        doc.frontmatter.status,
        crate::domain::discovery::DiscoveryStatus::Converted
    );
    unguard_worktrees(&root);
}

/// Without a discovery doc naming it, a session has no name to promote.
#[test]
fn convert_refuses_a_session_no_discovery_claims() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let session = start_discovery_session(&ctx);

    let failure = convert(
        &ctx,
        &ConvertInput {
            session_id: session,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.convert_no_discovery");
}

#[test]
fn conversion_lifts_discovery_md_into_feature_dir() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let session = start_discovery_session(&ctx);
    let session_id = SessionId::new(&session).unwrap();
    let view_dir = layout.discovery_session(&session_id);

    // Create a discovery doc inside the discovery session view dir
    let session_ctx = Ctx::new(view_dir.clone());
    crate::action::discovery::create::create(
        &session_ctx,
        crate::action::discovery::create::CreateInput {
            name: "checkout".to_owned(),
            title: Some("Checkout Flow".to_owned()),
        },
    )
    .unwrap();

    assert!(fs::is_file(&view_dir.join("discovery.md")).unwrap());
    assert!(!fs::exists(&layout.discovery_doc(&FeatureName::new("checkout").unwrap())).unwrap());

    // Convert
    let report = convert(
        &ctx,
        &ConvertInput {
            session_id: session.clone(),
        },
    )
    .unwrap();

    assert_eq!(report.value.feature.as_str(), "checkout");
    let feature_doc_path = layout.discovery_doc(&FeatureName::new("checkout").unwrap());
    assert!(fs::is_file(&feature_doc_path).unwrap());
    assert!(!fs::exists(&view_dir.join("discovery.md")).unwrap());

    let doc = crate::store::discovery::parse(&fs::read_text(&feature_doc_path).unwrap().unwrap());
    assert_eq!(doc.frontmatter.name, "checkout");
    assert_eq!(
        doc.frontmatter.status,
        crate::domain::discovery::DiscoveryStatus::Converted
    );

    unguard_worktrees(&root);
}

#[test]
fn conversion_resumes_idempotently_from_lift_discovery() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let old_dir = discovery_view_dir(&layout);

    // Write a discovery doc into the feature root
    let feat = feature_name();
    let feature_doc = layout.discovery_doc(&feat);
    fs::write_text(
        &feature_doc,
        &format!(
            "---
name: checkout
title: Checkout
status: exploring
sessions:
  - {DISCOVERY_ID}
updated_at: {STARTED_AT}
---
# Checkout
"
        ),
    )
    .unwrap();

    let session_id = SessionId::new(DISCOVERY_ID).unwrap();
    let transition = Transition {
        session_id: session_id.clone(),
        source: old_dir.clone(),
        feature: feat.clone(),
        step: Step::LiftDiscovery,
    };
    write_transition(&layout, &feat, &transition).unwrap();

    let report = convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap();

    assert_eq!(report.value.session_id, DISCOVERY_ID);
    assert!(fs::is_file(&feature_doc).unwrap());
    let doc = crate::action::discovery::load(&layout, &feat).unwrap();
    assert_eq!(
        doc.frontmatter.status,
        crate::domain::discovery::DiscoveryStatus::Converted
    );

    unguard_worktrees(&root);
}

#[test]
fn convert_resolves_name_from_session_rooted_discovery_doc() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let session = start_discovery_session(&ctx);
    let session_id = SessionId::new(&session).unwrap();
    let view_dir = layout.discovery_session(&session_id);

    // Write discovery.md inside the session view dir naming "new-feature"
    let session_doc = view_dir.join("discovery.md");
    fs::write_text(
        &session_doc,
        &format!(
            "---
name: new-feature
title: New Feature
status: exploring
sessions:
  - {session}
updated_at: {STARTED_AT}
---
# New Feature
"
        ),
    )
    .unwrap();

    let report = convert(
        &ctx,
        &ConvertInput {
            session_id: session.clone(),
        },
    )
    .unwrap();

    assert_eq!(report.value.feature.as_str(), "new-feature");
    let feature_doc = layout.discovery_doc(&FeatureName::new("new-feature").unwrap());
    assert!(fs::is_file(&feature_doc).unwrap());

    unguard_worktrees(&root);
}

#[test]
fn convert_refuses_when_multiple_discoveries_claim_session() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let session = start_discovery_session(&ctx);

    // 1. Discovery doc 1 in feature dir
    let feat1 = FeatureName::new("feat-one").unwrap();
    fs::ensure_dir(&layout.feature_dir(&feat1)).unwrap();
    fs::write_text(
        &layout.discovery_doc(&feat1),
        &format!(
            "---
name: feat-one
title: Feat One
status: exploring
sessions:
  - {session}
updated_at: {STARTED_AT}
---
"
        ),
    )
    .unwrap();

    // 2. Discovery doc 2 in another feature dir
    let feat2 = FeatureName::new("feat-two").unwrap();
    fs::ensure_dir(&layout.feature_dir(&feat2)).unwrap();
    fs::write_text(
        &layout.discovery_doc(&feat2),
        &format!(
            "---
name: feat-two
title: Feat Two
status: exploring
sessions:
  - {session}
updated_at: {STARTED_AT}
---
"
        ),
    )
    .unwrap();

    let failure = convert(
        &ctx,
        &ConvertInput {
            session_id: session,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.convert_discovery_ambiguous");

    unguard_worktrees(&root);
}

/// Converting into a feature with a declared base prepares that base: the
/// branch the origin gained after sync is fetched, cut and linked, and a
/// repo without it warns instead of failing the conversion.
#[test]
fn convert_prepares_the_target_features_base_view() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let api_origin = root.parent().unwrap().join("origins").join("api");
    git(&api_origin, &["checkout", "-b", "develop"]);
    std::fs::write(api_origin.join("DEVELOP.md"), "develop\n").unwrap();
    git(&api_origin, &["add", "DEVELOP.md"]);
    git(&api_origin, &["commit", "-m", "develop"]);
    git(&api_origin, &["checkout", "main"]);
    crate::action::feature::create::create(
        &ctx,
        crate::action::feature::create::CreateInput {
            name: "release-prep".to_owned(),
            branch: None,
            base: Some("develop".to_owned()),
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    let session = start_discovery_session(&ctx);
    associate_discovery(&ctx, "release-prep", &session);

    let report = convert(
        &ctx,
        &ConvertInput {
            session_id: session,
        },
    )
    .unwrap();

    let api_target = match fs::read_symlink(&report.value.view_dir.join("api")).unwrap() {
        fs::SymlinkTarget::Target(path) => path,
        other => panic!("expected a symlink, got {other:?}"),
    };
    assert!(
        api_target.as_str().ends_with(".ivar/repos/api/develop"),
        "api must link the base worktree: {api_target}"
    );
    assert_eq!(
        std::fs::read_to_string(root.join(".ivar/repos/api/develop/DEVELOP.md")).unwrap(),
        "develop\n"
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.code == "session.base_absent" && warning.subject == "web"),
        "web has no develop: warnings: {:?}",
        report.warnings
    );
    unguard_worktrees(&root);
}
