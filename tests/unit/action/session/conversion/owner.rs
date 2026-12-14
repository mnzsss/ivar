#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;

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
