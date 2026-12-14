#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;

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
