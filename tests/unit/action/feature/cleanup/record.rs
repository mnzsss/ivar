use super::*;

#[test]
fn record_pointing_outside_update_pages_refused() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    fs::ensure_dir(&layout.update_pages_dir()).unwrap();
    let record_file = layout
        .page_dir(PageKind::Product)
        .join("001-checkout.cleanup.json");
    fs::ensure_dir(record_file.parent().unwrap()).unwrap();
    fs::write_text(
        &record_file,
        r#"{
            "schema_version": 1, "feature": "checkout", "branch": "checkout", "fingerprint": "1234",
            "approvals": {
                "delivery": { "approved": true, "at": "2026-08-28T12:00:00Z" },
                "documentation": { "decision": "not_required", "paths": [], "reason": "Refactoring", "at": "2026-08-28T12:05:00Z" },
                "teardown": { "approved": true, "at": "2026-08-28T12:10:00Z" }
            },
            "outcome": null
        }"#,
    )
    .unwrap();

    let err = cleanup(
        &ctx,
        CleanupInput {
            feature: "checkout".to_owned(),
            preview: false,
            record: Some(Utf8PathBuf::from(
                "docs/memory/product/001-checkout.cleanup.json",
            )),
            session_id: None,
        },
    )
    .unwrap_err();

    assert_eq!(err.code, "feature.cleanup_record_outside_docs_updates");
}

#[test]
fn fully_valid_record_executes_teardown_removes_local_branches_and_writes_outcome() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let name = FeatureName::new("checkout").unwrap();
    let branch = BranchName::new("checkout").unwrap();
    let repo = RepoName::new("api").unwrap();
    let bare = layout.repo_bare(&repo);
    let worktree = layout.repo_worktree(&repo, &branch);
    let plan_dir = layout.plan_dir(&name);
    let feature_dir = layout.feature_dir(&name);
    let git_sys = git::System;

    // Verify initial state
    fs::ensure_dir(&plan_dir).unwrap();
    assert!(fs::is_dir(&worktree).unwrap());
    assert!(fs::is_dir(&plan_dir).unwrap());
    assert!(fs::is_dir(&feature_dir).unwrap());
    assert!(git_sys.revision_commit(&bare, "checkout").is_ok());

    // 1. Get preview to read canonical fingerprint
    let preview = run_preview(&root);
    assert!(preview.blockers.is_empty());

    // 2. Write valid record under docs/memory/update/
    fs::ensure_dir(&layout.update_pages_dir()).unwrap();
    let record_rel_path = Utf8PathBuf::from("docs/memory/update/001-checkout.cleanup.json");
    let record_file = root.join(&record_rel_path);
    fs::write_text(
        &record_file,
        &format!(
            r#"{{
                "schema_version": 1,
                "feature": "checkout",
                "branch": "checkout",
                "fingerprint": "{}",
                "approvals": {{
                    "delivery": {{ "approved": true, "at": "2026-08-28T12:00:00Z" }},
                    "documentation": {{ "decision": "written", "paths": ["docs/memory/product/001-checkout.md"], "reason": null, "at": "2026-08-28T12:05:00Z" }},
                    "teardown": {{ "approved": true, "at": "2026-08-28T12:10:00Z" }}
                }},
                "outcome": null
            }}"#,
            preview.fingerprint
        ),
    )
    .unwrap();

    // 3. Apply cleanup with record
    let outcome = cleanup(
        &ctx,
        CleanupInput {
            feature: "checkout".to_owned(),
            preview: false,
            record: Some(record_rel_path.clone()),
            session_id: None,
        },
    )
    .unwrap();

    let apply = outcome.value.apply_outcome.expect("expected apply outcome");
    assert!(apply.feature_removed);
    assert_eq!(apply.worktrees.len(), 1);
    assert!(apply.worktrees[0].removed);
    assert_eq!(apply.branches.len(), 1);
    assert!(apply.branches[0].deleted);

    // Verify filesystem and git teardown
    assert!(!fs::is_dir(&worktree).unwrap());
    assert!(!fs::is_dir(&plan_dir).unwrap());
    assert!(!fs::is_dir(&feature_dir).unwrap());
    assert!(git_sys.revision_commit(&bare, "checkout").is_err());
    assert!(Feature::read(&layout, &name).unwrap().is_none());

    // Verify record updated with outcome
    assert!(fs::is_file(&record_file).unwrap());
    let content = fs::read_text(&record_file).unwrap().unwrap();
    let record: CleanupRecord = serde_json::from_str(&content).unwrap();
    let recorded_outcome = record.outcome.expect("expected recorded outcome");
    assert!(recorded_outcome.feature_removed);
    assert!(recorded_outcome.worktrees[0].removed);
    assert!(recorded_outcome.branches[0].deleted);

    // Re-running apply on completed record is refused
    let err = cleanup(
        &ctx,
        CleanupInput {
            feature: "checkout".to_owned(),
            preview: false,
            record: Some(record_rel_path),
            session_id: None,
        },
    )
    .unwrap_err();

    assert_eq!(err.code, "feature.cleanup_record_invalid");
}

#[test]
fn record_fingerprint_mismatch_refused() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());

    fs::ensure_dir(&layout.update_pages_dir()).unwrap();
    let record_file = layout.update_pages_dir().join("001-checkout.cleanup.json");
    fs::write_text(
        &record_file,
        r#"{
            "schema_version": 1,
            "feature": "checkout",
            "branch": "checkout",
            "fingerprint": "bad_fingerprint_hex",
            "approvals": {
                "delivery": { "approved": true, "at": "2026-08-28T12:00:00Z" },
                "documentation": { "decision": "not_required", "paths": [], "reason": "Internal refactor", "at": "2026-08-28T12:05:00Z" },
                "teardown": { "approved": true, "at": "2026-08-28T12:10:00Z" }
            },
            "outcome": null
        }"#,
    )
    .unwrap();

    let err = cleanup(
        &ctx,
        CleanupInput {
            feature: "checkout".to_owned(),
            preview: false,
            record: Some(Utf8PathBuf::from(
                "docs/memory/update/001-checkout.cleanup.json",
            )),
            session_id: None,
        },
    )
    .unwrap_err();

    assert_eq!(err.code, "feature.cleanup_fingerprint_mismatch");
    assert!(
        !err.fix_actions
            .iter()
            .any(|fix| fix.code == "feature.cleanup_forge_moved"),
        "a feature local git can judge must not blame the forge: {err:?}"
    );
}

#[test]
fn record_unapproved_delivery_or_teardown_refused() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());

    let preview = run_preview(&root);

    fs::ensure_dir(&layout.update_pages_dir()).unwrap();
    let record_file = layout.update_pages_dir().join("001-checkout.cleanup.json");
    fs::write_text(
        &record_file,
        &format!(
            r#"{{
                "schema_version": 1,
                "feature": "checkout",
                "branch": "checkout",
                "fingerprint": "{}",
                "approvals": {{
                    "delivery": {{ "approved": false, "at": "2026-08-28T12:00:00Z" }},
                    "documentation": {{ "decision": "not_required", "paths": [], "reason": "Internal refactor", "at": "2026-08-28T12:05:00Z" }},
                    "teardown": {{ "approved": true, "at": "2026-08-28T12:10:00Z" }}
                }},
                "outcome": null
            }}"#,
            preview.fingerprint
        ),
    )
    .unwrap();

    let err = cleanup(
        &ctx,
        CleanupInput {
            feature: "checkout".to_owned(),
            preview: false,
            record: Some(Utf8PathBuf::from(
                "docs/memory/update/001-checkout.cleanup.json",
            )),
            session_id: None,
        },
    )
    .unwrap_err();

    assert_eq!(err.code, "feature.cleanup_delivery_not_approved");

    // Test teardown unapproved
    fs::write_text(
        &record_file,
        &format!(
            r#"{{
                "schema_version": 1,
                "feature": "checkout",
                "branch": "checkout",
                "fingerprint": "{}",
                "approvals": {{
                    "delivery": {{ "approved": true, "at": "2026-08-28T12:00:00Z" }},
                    "documentation": {{ "decision": "not_required", "paths": [], "reason": "Internal refactor", "at": "2026-08-28T12:05:00Z" }},
                    "teardown": {{ "approved": false, "at": "2026-08-28T12:10:00Z" }}
                }},
                "outcome": null
            }}"#,
            preview.fingerprint
        ),
    )
    .unwrap();

    let err = cleanup(
        &ctx,
        CleanupInput {
            feature: "checkout".to_owned(),
            preview: false,
            record: Some(Utf8PathBuf::from(
                "docs/memory/update/001-checkout.cleanup.json",
            )),
            session_id: None,
        },
    )
    .unwrap_err();

    assert_eq!(err.code, "feature.cleanup_teardown_not_approved");
}

#[test]
fn record_feature_mismatch_refused() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());

    let preview = run_preview(&root);

    fs::ensure_dir(&layout.update_pages_dir()).unwrap();
    let record_file = layout.update_pages_dir().join("001-checkout.cleanup.json");
    fs::write_text(
        &record_file,
        &format!(
            r#"{{
                "schema_version": 1,
                "feature": "other-feature",
                "branch": "checkout",
                "fingerprint": "{}",
                "approvals": {{
                    "delivery": {{ "approved": true, "at": "2026-08-28T12:00:00Z" }},
                    "documentation": {{ "decision": "not_required", "paths": [], "reason": "Internal refactor", "at": "2026-08-28T12:05:00Z" }},
                    "teardown": {{ "approved": true, "at": "2026-08-28T12:10:00Z" }}
                }},
                "outcome": null
            }}"#,
            preview.fingerprint
        ),
    )
    .unwrap();

    let err = cleanup(
        &ctx,
        CleanupInput {
            feature: "checkout".to_owned(),
            preview: false,
            record: Some(Utf8PathBuf::from(
                "docs/memory/update/001-checkout.cleanup.json",
            )),
            session_id: None,
        },
    )
    .unwrap_err();

    assert_eq!(err.code, "feature.cleanup_record_feature_mismatch");
}

#[test]
fn record_fingerprint_with_a_sha256_prefix_is_accepted() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let preview = run_preview(&root);
    fs::ensure_dir(&layout.update_pages_dir()).unwrap();
    let record_rel_path = Utf8PathBuf::from("docs/memory/update/001-checkout.cleanup.json");
    fs::write_text(
        &root.join(&record_rel_path),
        &format!(
            r#"{{
                "schema_version": 2,
                "feature": "checkout",
                "branch": "checkout",
                "fingerprint": "sha256:{}",
                "approvals": {{
                    "delivery": {{ "approved": true, "at": "2026-08-28T12:00:00Z" }},
                    "teardown": {{ "approved": true, "at": "2026-08-28T12:10:00Z" }}
                }},
                "outcome": null
            }}"#,
            preview.fingerprint
        ),
    )
    .unwrap();

    let outcome = cleanup(
        &ctx,
        CleanupInput {
            feature: "checkout".to_owned(),
            preview: false,
            record: Some(record_rel_path),
            session_id: None,
        },
    )
    .unwrap();

    assert!(
        outcome
            .value
            .apply_outcome
            .expect("expected apply outcome")
            .feature_removed
    );
}

const MIGRATION_COMMAND: &str = "mkdir -p docs/memory && mv docs/updates docs/memory/update";

fn refuse_record(root: &Utf8PathBuf, record: &str) -> crate::error::Failure {
    cleanup(
        &Ctx::new(root.clone()),
        CleanupInput {
            feature: "checkout".to_owned(),
            preview: false,
            record: Some(Utf8PathBuf::from(record)),
            session_id: None,
        },
    )
    .unwrap_err()
}

fn write_legacy_page(root: &Utf8PathBuf) {
    let page = root.join("docs/updates/001-checkout.md");
    fs::ensure_dir(page.parent().unwrap()).unwrap();
    fs::write_text(&page, "# Checkout\n").unwrap();
    fs::write_text(&page.with_file_name("001-checkout.cleanup.json"), "{}").unwrap();
}

#[test]
fn missing_update_directory_is_reported_as_missing_not_as_outside() {
    let (_guard, root) = hall_with_feature(&["api"], None);

    let err = refuse_record(&root, "docs/memory/update/001-checkout.cleanup.json");

    assert_eq!(err.code, "feature.cleanup_record_outside_docs_updates");
    assert!(err.what.contains("does not exist"), "{}", err.what);
    assert!(!err.what.contains("must resolve inside"), "{}", err.what);
    assert!(err.fix_actions.is_empty());
}

#[test]
fn legacy_updates_folder_gets_the_doctor_migration_command() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    write_legacy_page(&root);

    let err = refuse_record(&root, "docs/updates/001-checkout.cleanup.json");

    assert_eq!(err.code, "feature.cleanup_record_outside_docs_updates");
    assert!(err.what.contains("does not exist"), "{}", err.what);
    let commands: Vec<_> = err
        .fix_actions
        .iter()
        .filter_map(|f| f.command.as_deref())
        .collect();
    assert_eq!(commands, [MIGRATION_COMMAND]);

    let doctor_fix = crate::action::hall::doctor(&Ctx::new(root.clone()))
        .unwrap()
        .value
        .findings
        .into_iter()
        .find(|d| d.code == "memory.legacy_docs")
        .expect("doctor reports the legacy folder")
        .fix
        .action;
    assert_eq!(commands[0], doctor_fix);
}

#[test]
fn record_in_legacy_updates_is_refused_with_the_fix_even_when_the_new_root_exists() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    write_legacy_page(&root);
    fs::ensure_dir(&Layout::at(root.clone()).update_pages_dir()).unwrap();

    let err = refuse_record(&root, "docs/updates/001-checkout.cleanup.json");

    assert_eq!(err.code, "feature.cleanup_record_outside_docs_updates");
    assert!(err.what.contains("must resolve inside"), "{}", err.what);
    let commands: Vec<_> = err
        .fix_actions
        .iter()
        .filter_map(|f| f.command.as_deref())
        .collect();
    assert_eq!(
        commands,
        ["mkdir -p docs/memory && mv -n docs/updates/* docs/memory/update/"]
    );
}

#[test]
fn legacy_folder_without_pages_adds_no_fix() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    fs::ensure_dir(&root.join("docs/updates")).unwrap();

    let err = refuse_record(&root, "docs/updates/001-checkout.cleanup.json");

    assert_eq!(err.code, "feature.cleanup_record_outside_docs_updates");
    assert!(err.fix_actions.is_empty());
}

fn valid_record_json(fingerprint: &str) -> String {
    format!(
        r#"{{
            "schema_version": 2, "feature": "checkout", "branch": "checkout", "fingerprint": "{fingerprint}",
            "approvals": {{
                "delivery": {{ "approved": true, "at": "2026-08-28T12:00:00Z" }},
                "teardown": {{ "approved": true, "at": "2026-08-28T12:10:00Z" }}
            }},
            "outcome": null
        }}"#
    )
}

fn write_update_file(root: &Utf8PathBuf, name: &str, text: &str) {
    let path = root.join("docs/memory/update").join(name);
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(&path, text).unwrap();
}

#[test]
fn record_repeating_another_files_number_is_refused() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    let preview = run_preview(&root);
    write_update_file(&root, "002-other.md", "# Other\n");
    write_update_file(
        &root,
        "002-checkout.cleanup.json",
        &valid_record_json(&preview.fingerprint),
    );

    let err = refuse_record(&root, "docs/memory/update/002-checkout.cleanup.json");

    assert_eq!(err.code, "feature.cleanup_record_number_invalid");
}

#[test]
fn record_without_a_number_is_refused() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    let preview = run_preview(&root);
    write_update_file(
        &root,
        "checkout.cleanup.json",
        &valid_record_json(&preview.fingerprint),
    );

    let err = refuse_record(&root, "docs/memory/update/checkout.cleanup.json");

    assert_eq!(err.code, "feature.cleanup_record_number_invalid");
}

#[test]
fn record_stays_valid_when_a_higher_number_appears_later() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    let preview = run_preview(&root);
    write_update_file(
        &root,
        "008-checkout.cleanup.json",
        &valid_record_json(&preview.fingerprint),
    );
    write_update_file(&root, "009-later.md", "# Later\n");

    // Only a missing or repeated number is refused, so a retry after later
    // files raised the maximum still applies.
    let layout = Layout::at(root.clone());
    let record = Utf8PathBuf::from("docs/memory/update/008-checkout.cleanup.json");
    for _ in 0..2 {
        super::record::load_and_validate_record(&record, &layout, "checkout").unwrap();
    }
}

/// An open writer reservation outlives the feature directory, so cleanup apply
/// refuses to tear the feature down until it is reconciled.
#[test]
fn apply_refuses_while_the_feature_holds_an_open_writer_reservation() {
    let (_guard, root) = hall_with_feature(&["api"], None);
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let name = FeatureName::new("checkout").unwrap();
    let preview = run_preview(&root);

    fs::ensure_dir(&layout.update_pages_dir()).unwrap();
    let record_rel_path = Utf8PathBuf::from("docs/memory/update/001-checkout.cleanup.json");
    fs::write_text(
        &root.join(&record_rel_path),
        &format!(
            r#"{{
                "schema_version": 1,
                "feature": "checkout",
                "branch": "checkout",
                "fingerprint": "{}",
                "approvals": {{
                    "delivery": {{ "approved": true, "at": "2026-08-28T12:00:00Z" }},
                    "documentation": {{ "decision": "not_required", "paths": [], "reason": "Refactoring", "at": "2026-08-28T12:05:00Z" }},
                    "teardown": {{ "approved": true, "at": "2026-08-28T12:10:00Z" }}
                }},
                "outcome": null
            }}"#,
            preview.fingerprint
        ),
    )
    .unwrap();
    crate::action::feature::open_writers::tests::reserve_writer(&layout, "checkout");

    let err = cleanup(
        &ctx,
        CleanupInput {
            feature: "checkout".to_owned(),
            preview: false,
            record: Some(record_rel_path),
            session_id: None,
        },
    )
    .unwrap_err();
    assert_eq!(err.code, "feature.open_writers");
    assert!(fs::is_dir(&layout.feature_dir(&name)).unwrap());
    assert!(
        fs::is_dir(&layout.repo_worktree(
            &RepoName::new("api").unwrap(),
            &BranchName::new("checkout").unwrap()
        ))
        .unwrap()
    );
}
