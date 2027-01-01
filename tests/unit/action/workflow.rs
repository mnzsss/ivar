#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::action::hall::{self, InitInput};
use crate::infra::fs;
use crate::test_support::hall_root;
use camino::Utf8PathBuf;

fn init(ctx: &Ctx) {
    hall::init(
        ctx,
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: Some("acme".to_owned()),
            provider: None,
            git: false,
            origin: None,
        },
    )
    .unwrap();
}

#[test]
fn a_new_hall_inherits_every_stage() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root);
    init(&ctx);
    let outcome = resolve(&ctx, &ResolveInput::default()).unwrap().value;
    let json = serde_json::to_value(&outcome).unwrap();
    assert_eq!(json["schema"], RESOLVE_SCHEMA);
    assert_eq!(json["roles"]["plan"]["source"], "inherit");
    assert_eq!(json["fallback_cooldown_seconds"], 300);
}

#[test]
fn an_override_naming_an_unregistered_provider_is_blocked() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root);
    init(&ctx);
    let failure = resolve(
        &ctx,
        &ResolveInput {
            override_json: Some(
                r#"{"models":{"plan":[{"provider":"codex","model":"sol"}]}}"#.into(),
            ),
            ..ResolveInput::default()
        },
    )
    .unwrap_err();
    assert_eq!(failure.code, "workflow.invalid_policy");
}

#[test]
fn a_malformed_override_is_blocked() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root);
    init(&ctx);
    let failure = resolve(
        &ctx,
        &ResolveInput {
            override_json: Some("not json".into()),
            ..ResolveInput::default()
        },
    )
    .unwrap_err();
    assert_eq!(failure.code, "workflow.invalid_override");
}

#[test]
fn the_local_overlay_replaces_a_stage_and_a_bad_key_blocks() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    init(&ctx);
    fs::write_atomic(
        &root.join(".ivar/local.json"),
        br#"{"workflow":{"models":{"plan":[{"provider":"claude-code","model":"opus"}]}}}"#,
    )
    .unwrap();
    let json =
        serde_json::to_value(resolve(&ctx, &ResolveInput::default()).unwrap().value).unwrap();
    assert_eq!(json["roles"]["plan"]["source"], "local");
    fs::write_atomic(
        &root.join(".ivar/local.json"),
        br#"{"workflow":{"models":{"review":[]}}}"#,
    )
    .unwrap();
    assert!(resolve(&ctx, &ResolveInput::default()).is_err());
}

fn receipt(id: &str) -> crate::domain::feature::RunReceipt {
    crate::domain::feature::RunReceipt::start(
        RunId::new(id).unwrap(),
        FeatureName::new("checkout").unwrap(),
        "plan.md",
        "fp",
        crate::domain::feature::RunBaseline::empty(),
        crate::domain::name::SessionId::new("00000000-0000-4000-8000-0000000000aa").unwrap(),
        crate::domain::provider::Provider::ClaudeCode,
        None,
        "2026-01-01T00:00:00Z",
    )
}

/// A restart takes the run lock to replace the receipt. A resolver that gave
/// an override must not read the old run and then write after the restart: the
/// override on disk belongs to the run that is current when it is written.
#[test]
fn an_override_is_written_for_the_run_current_under_the_run_lock() {
    const OLD: &str = "00000000-0000-4000-8000-0000000000a1";
    const NEW: &str = "00000000-0000-4000-8000-0000000000b2";
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    init(&ctx);
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("checkout").unwrap();
    receipt(OLD).write(&layout).unwrap();

    let restart = crate::action::execute::lock_run(&layout, &feature).unwrap();
    let resolver = {
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            resolve(
                &ctx,
                &ResolveInput {
                    override_json: Some(r#"{"fallback_cooldown_seconds":60}"#.into()),
                    feature: Some("checkout".into()),
                },
            )
            .unwrap()
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(300));
    receipt(NEW).write(&layout).unwrap();
    drop(restart);

    let outcome = serde_json::to_value(resolver.join().unwrap().value).unwrap();
    assert_eq!(outcome["override_run_id"], NEW, "{outcome}");
    let kept = RunOverride::read(&layout, &feature).unwrap().unwrap();
    assert_eq!(kept.run_id.to_string(), NEW);
}

fn keep_cooldown(ctx: &Ctx) -> Outcome<ResolveOutcome> {
    resolve(
        ctx,
        &ResolveInput {
            override_json: Some(r#"{"fallback_cooldown_seconds":60}"#.into()),
            feature: Some("checkout".into()),
        },
    )
}

/// A rename holds the routing state, not the run lock. An override written
/// while it is held would land in a directory the rename is about to move, or
/// recreate the old one.
#[test]
fn an_override_is_written_only_once_the_routing_state_is_free() {
    const RUN: &str = "00000000-0000-4000-8000-0000000000a1";
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root);
    init(&ctx);
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("checkout").unwrap();
    receipt(RUN).write(&layout).unwrap();

    let renaming = crate::store::workflow_state::hold(&layout).unwrap();
    let resolver = {
        let ctx = ctx.clone();
        std::thread::spawn(move || keep_cooldown(&ctx).unwrap())
    };
    std::thread::sleep(std::time::Duration::from_millis(300));
    assert!(
        RunOverride::read(&layout, &feature).unwrap().is_none(),
        "the override was written while the routing state was held"
    );
    drop(renaming);
    resolver.join().unwrap();
    assert_eq!(
        RunOverride::read(&layout, &feature)
            .unwrap()
            .unwrap()
            .run_id
            .to_string(),
        RUN
    );
}

#[test]
fn an_override_is_refused_while_a_rename_of_the_feature_is_interrupted() {
    const RUN: &str = "00000000-0000-4000-8000-0000000000a1";
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root);
    init(&ctx);
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("checkout").unwrap();
    receipt(RUN).write(&layout).unwrap();
    let marker = layout.feature_dir(&feature).join(".renaming");
    fs::write_atomic(&marker, b"{}").unwrap();

    let refused = keep_cooldown(&ctx).unwrap_err();
    assert_eq!(refused.code, "workflow.override_rename_pending");
    assert!(RunOverride::read(&layout, &feature).unwrap().is_none());

    std::fs::remove_file(&marker).unwrap();
    keep_cooldown(&ctx).unwrap();
    assert!(RunOverride::read(&layout, &feature).unwrap().is_some());
}

/// The run lock was taken for a feature name that no longer resolves to a run
/// by the time the routing state is held (a rename moved it): nothing is written
/// under the old name.
#[test]
fn an_override_is_not_written_under_a_name_that_no_longer_has_the_run() {
    const RUN: &str = "00000000-0000-4000-8000-0000000000a1";
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root);
    init(&ctx);
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("checkout").unwrap();
    receipt(RUN).write(&layout).unwrap();
    let live = execute::lock_live_run(&layout, &feature).unwrap().unwrap();
    let active = ActiveRun {
        feature: feature.clone(),
        run: live.receipt.id.clone(),
        _live: live,
    };
    std::fs::remove_dir_all(layout.execution_dir(&feature)).unwrap();

    let refused = confirm_override_target(&layout, &active).unwrap_err();
    assert_eq!(refused.code, "workflow.override_run_superseded");
}

/// A rename that completes between the existence check and the lock removes
/// the execution directory; taking the run lock then must not recreate it, or a
/// rename back to the old name finds it occupied.
#[test]
fn the_run_lock_never_recreates_a_missing_execution_directory() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root);
    init(&ctx);
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("checkout").unwrap();
    let dir = layout.execution_dir(&feature);
    assert!(!dir.exists());

    assert!(
        execute::lock_existing_run(&layout, &feature)
            .unwrap()
            .is_none()
    );
    assert!(execute::lock_live_run(&layout, &feature).unwrap().is_none());
    assert!(!dir.exists());
}
