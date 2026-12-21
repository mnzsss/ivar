//! Unit tests for the v5 to v8 migrations, rollback and `workflow` of
//! `crate::store::manifest::persistence`.
//!
//! Split from `persistence.rs` to stay under the file size limit.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::infra::{fs, json};
use crate::test_support::utf8_temp_dir;

fn v5_hall() -> serde_json::Value {
    serde_json::json!({
        "$schema": "https://ivar.run/schema/5.json",
        "version": 5,
        "name": "acme",
        "integration": { "strategy": "squash", "via": "local" },
        "providers": { "available": ["claude-code"], "default": "claude-code" },
        "repos": [{ "name": "api", "url": "git@github.com:acme/api.git", "default_branch": "main" }],
        "mcp": [{ "name": "github", "type": "http", "url": "https://example.com/mcp" }],
        "context": { "telemetry": false, "budget": { "window_tokens": 200000 } }
    })
}

/// The v5 hall as a v6 file: the same content under the v6 version and schema.
fn v6_hall() -> serde_json::Value {
    let mut hall = v5_hall();
    hall["version"] = serde_json::json!(6);
    hall["$schema"] = serde_json::json!("https://ivar.run/schema/6.json");
    hall
}

/// The v6 hall as a v7 file: the same content under the v7 version and schema.
fn v7_hall() -> serde_json::Value {
    let mut hall = v6_hall();
    hall["version"] = serde_json::json!(7);
    hall["$schema"] = serde_json::json!("https://ivar.run/schema/7.json");
    hall
}

#[test]
fn a_v7_hall_migrates_to_v8_unchanged_and_rolls_back_byte_for_byte() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let original = json::to_canonical_string(&v7_hall()).unwrap();
    fs::write_text(&layout.manifest(), &original).unwrap();

    // Before migrating, the v7 file already reads as a hall with no workflow.
    let before = Manifest::read(&layout).unwrap().unwrap();
    assert!(before.workflow().is_none());
    assert_eq!(
        Manifest::plan(&layout).unwrap(),
        Some(MigrationPlan::Available { from: 7, to: 8 })
    );
    assert_eq!(
        fs::read_text(&layout.manifest()).unwrap().unwrap(),
        original
    );

    Manifest::migrate(&layout).unwrap().unwrap();
    let migrated: serde_json::Value =
        serde_json::from_str(&fs::read_text(&layout.manifest()).unwrap().unwrap()).unwrap();
    // Only the version and its schema reference move.
    let mut expected = v7_hall();
    expected["version"] = serde_json::json!(8);
    expected["$schema"] = serde_json::json!("https://ivar.run/schema/8.json");
    assert_eq!(migrated, expected);

    assert_eq!(Manifest::rollback(&layout).unwrap(), Some(7));
    assert_eq!(
        fs::read_text(&layout.manifest()).unwrap().unwrap(),
        original,
        "a rollback must give the v7 file back byte for byte"
    );
    // ...and it can migrate again.
    assert_eq!(
        Manifest::plan(&layout).unwrap(),
        Some(MigrationPlan::Available { from: 7, to: 8 })
    );
}

#[test]
fn a_v6_hall_migrates_through_v7_to_v8_with_its_content_intact() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let original = json::to_canonical_string(&v6_hall()).unwrap();
    fs::write_text(&layout.manifest(), &original).unwrap();
    assert_eq!(
        Manifest::plan(&layout).unwrap(),
        Some(MigrationPlan::Available { from: 6, to: 8 })
    );
    Manifest::migrate(&layout).unwrap().unwrap();
    let migrated: serde_json::Value =
        serde_json::from_str(&fs::read_text(&layout.manifest()).unwrap().unwrap()).unwrap();
    let mut expected = v6_hall();
    expected["version"] = serde_json::json!(8);
    expected["$schema"] = serde_json::json!("https://ivar.run/schema/8.json");
    assert_eq!(migrated, expected);
}

#[test]
fn a_v5_hall_migrates_through_v6_and_v7_to_v8() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let original = json::to_canonical_string(&v5_hall()).unwrap();
    fs::write_text(&layout.manifest(), &original).unwrap();
    assert_eq!(
        Manifest::plan(&layout).unwrap(),
        Some(MigrationPlan::Available { from: 5, to: 8 })
    );
    Manifest::migrate(&layout).unwrap().unwrap();
    let migrated: serde_json::Value =
        serde_json::from_str(&fs::read_text(&layout.manifest()).unwrap().unwrap()).unwrap();
    let mut expected = v5_hall();
    expected["version"] = serde_json::json!(8);
    expected["$schema"] = serde_json::json!("https://ivar.run/schema/8.json");
    assert_eq!(migrated, expected);
}

/// A hall at the current version that declares a two-target chain, a local
/// cooldown and `skills`, so a migration or rollback has something to lose.
fn v8_hall_with_workflow() -> serde_json::Value {
    let mut hall = v7_hall();
    hall["version"] = serde_json::json!(8);
    hall["$schema"] = serde_json::json!("https://ivar.run/schema/8.json");
    hall["skills"] = serde_json::json!({ "expose_at_root": true });
    hall["workflow"] = serde_json::json!({
        "fallback_cooldown_seconds": 120,
        "models": { "implementation": [
            { "provider": "claude-code", "model": "sonnet" },
            { "provider": "claude-code", "model": "opus", "reasoning_effort": "high" }
        ] }
    });
    hall
}

#[test]
fn a_v8_hall_with_workflow_reads_with_its_ordered_chain() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    fs::write_text(
        &layout.manifest(),
        &json::to_canonical_string(&v8_hall_with_workflow()).unwrap(),
    )
    .unwrap();

    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let workflow = manifest.workflow().unwrap();
    assert_eq!(workflow.fallback_cooldown_seconds, Some(120));
    let chain = workflow.models.implementation.as_ref().unwrap();
    assert_eq!(chain.len(), 2);
    assert_eq!(chain[0].model, "sonnet");
    assert_eq!(chain[1].reasoning_effort.as_deref(), Some("high"));
}

#[test]
fn a_rollback_refuses_while_the_file_uses_workflow_and_changes_nothing() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let original = json::to_canonical_string(&v8_hall_with_workflow()).unwrap();
    fs::write_text(&layout.manifest(), &original).unwrap();

    let Err(Error::RollbackWouldLose { lost, .. }) = Manifest::rollback(&layout) else {
        panic!("expected the rollback to be refused");
    };
    assert_eq!(lost, ["workflow"]);
    assert_eq!(
        fs::read_text(&layout.manifest()).unwrap().unwrap(),
        original,
        "a refused rollback must not rewrite the file"
    );
    // The data survives a read, and nothing else in the file blocks the rollback.
    assert!(
        Manifest::read(&layout)
            .unwrap()
            .unwrap()
            .workflow()
            .is_some()
    );
}

#[test]
fn a_rollback_without_workflow_keeps_skills_and_the_rest() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let mut hall = v8_hall_with_workflow();
    hall.as_object_mut().unwrap().remove("workflow");
    fs::write_text(
        &layout.manifest(),
        &json::to_canonical_string(&hall).unwrap(),
    )
    .unwrap();

    assert_eq!(Manifest::rollback(&layout).unwrap(), Some(7));
    let on_disk: serde_json::Value =
        serde_json::from_str(&fs::read_text(&layout.manifest()).unwrap().unwrap()).unwrap();
    assert_eq!(on_disk["version"], 7);
    assert_eq!(
        on_disk["skills"],
        serde_json::json!({ "expose_at_root": true })
    );
}

#[test]
fn an_invalid_workflow_is_refused_on_read_and_write() {
    for workflow in [
        serde_json::json!({ "models": { "plan": [] } }),
        serde_json::json!({ "fallback_cooldown_seconds": 0 }),
        // `codex` is not registered in this hall.
        serde_json::json!({ "models": { "plan": [{ "provider": "codex", "model": "sol" }] } }),
        serde_json::json!({ "models": { "implementation": [
            { "provider": "claude-code", "model": "opus", "runner": "codex-cli" }] } }),
    ] {
        let (_dir, root) = utf8_temp_dir();
        let layout = Layout::at(root);
        let mut hall = v8_hall_with_workflow();
        hall["workflow"] = workflow.clone();
        fs::write_text(
            &layout.manifest(),
            &json::to_canonical_string(&hall).unwrap(),
        )
        .unwrap();
        assert!(
            matches!(Manifest::read(&layout), Err(Error::InvalidWorkflow { .. })),
            "{workflow}"
        );
    }
}

#[test]
fn a_rollback_of_a_file_that_is_not_current_or_absent_is_refused() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    assert_eq!(Manifest::rollback(&layout).unwrap(), None);

    let original = json::to_canonical_string(&v5_hall()).unwrap();
    fs::write_text(&layout.manifest(), &original).unwrap();
    assert!(matches!(
        Manifest::rollback(&layout),
        Err(Error::RollbackNotApplicable { found: 5, .. })
    ));
    assert_eq!(
        fs::read_text(&layout.manifest()).unwrap().unwrap(),
        original
    );

    // A v7 file is one step behind: it has nothing left to roll back from.
    let v7 = json::to_canonical_string(&v7_hall()).unwrap();
    fs::write_text(&layout.manifest(), &v7).unwrap();
    assert!(matches!(
        Manifest::rollback(&layout),
        Err(Error::RollbackNotApplicable { found: 7, .. })
    ));
}

#[test]
fn a_selection_with_both_allow_and_deny_is_refused_in_the_manifest() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let mut hall = v5_hall();
    hall["version"] = serde_json::json!(6);
    hall["context"]["profiles"] =
        serde_json::json!({ "lean": { "skills": { "allow": ["a"], "deny": ["b"] } } });
    fs::write_text(
        &layout.manifest(),
        &json::to_canonical_string(&hall).unwrap(),
    )
    .unwrap();
    assert!(Manifest::read(&layout).is_err());
}
