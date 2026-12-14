#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;

fn repo_facts() -> CleanupRepoFacts {
    CleanupRepoFacts {
        repo: RepoName::new("api").unwrap(),
        effective_base: Some(BranchName::new("main").unwrap()),
        feature_head: Some("feature".to_owned()),
        base_head: Some("base".to_owned()),
        local_branch_exists: true,
        worktree_exists: true,
        clone_exists: true,
        dirty_worktree: Some(false),
        unmerged_commits: Some(0),
        in_manifest: true,
        inspection_error: None,
        forge_delivery: None,
    }
}

#[test]
fn merged_repo_is_eligible() {
    let verdict = classify_cleanup(&CleanupFacts {
        repos: vec![repo_facts()],
        live_sessions: Vec::new(),
        session_inspection_error: None,
        memory_reviewed: false,
        closed_delivered: false,
    });

    assert!(verdict.blockers.is_empty());
}

#[test]
fn collects_all_repository_blockers() {
    let mut facts = repo_facts();
    facts.clone_exists = false;
    facts.worktree_exists = false;
    facts.dirty_worktree = Some(true);
    facts.unmerged_commits = Some(2);
    let verdict = classify_cleanup(&CleanupFacts {
        repos: vec![facts],
        live_sessions: vec![SessionId::new("2c6e6f1e-2d8a-4b3a-9c2a-6a7f6f9a1b2c").unwrap()],
        session_inspection_error: None,
        memory_reviewed: false,
        closed_delivered: false,
    });

    assert_eq!(verdict.blockers.len(), 5);
    assert!(
        verdict
            .blockers
            .iter()
            .any(|blocker| matches!(blocker, CleanupBlocker::LiveSessions { .. }))
    );
    assert!(
        verdict
            .blockers
            .iter()
            .any(|blocker| matches!(blocker, CleanupBlocker::MissingClone { .. }))
    );
    assert!(
        verdict
            .blockers
            .iter()
            .any(|blocker| matches!(blocker, CleanupBlocker::MissingWorktree { .. }))
    );
    assert!(
        verdict
            .blockers
            .iter()
            .any(|blocker| matches!(blocker, CleanupBlocker::DirtyWorktree { .. }))
    );
    assert!(
        verdict
            .blockers
            .iter()
            .any(|blocker| matches!(blocker, CleanupBlocker::UnmergedCommits { commits: 2, .. }))
    );
}

#[test]
fn a_feature_without_repos_review_or_delivery_stays_blocked() {
    let verdict = classify_cleanup(&CleanupFacts {
        repos: Vec::new(),
        live_sessions: Vec::new(),
        session_inspection_error: None,
        memory_reviewed: false,
        closed_delivered: false,
    });

    assert_eq!(verdict.blockers, vec![CleanupBlocker::EmptyFeature]);
    let message = CleanupBlocker::EmptyFeature.to_string();
    assert!(message.contains(
        "if it is still open and the work is delivered, approve its plan and close it with `ivar feature close <feature> --outcome delivered`"
    ));
    assert!(message.contains(
        "For intentionally empty or non-delivered features, use `ivar feature delete <feature>`"
    ));
}

#[test]
fn a_hall_only_feature_with_a_memory_review_is_eligible() {
    let verdict = classify_cleanup(&CleanupFacts {
        repos: Vec::new(),
        live_sessions: Vec::new(),
        session_inspection_error: None,
        memory_reviewed: true,
        closed_delivered: false,
    });

    assert!(verdict.blockers.is_empty());
}

#[test]
fn a_hall_only_feature_closed_as_delivered_with_an_approved_plan_is_eligible() {
    let verdict = classify_cleanup(&CleanupFacts {
        repos: Vec::new(),
        live_sessions: Vec::new(),
        session_inspection_error: None,
        memory_reviewed: false,
        closed_delivered: true,
    });

    assert!(verdict.blockers.is_empty());
}

#[test]
fn a_hall_only_feature_with_a_live_session_stays_blocked() {
    let verdict = classify_cleanup(&CleanupFacts {
        repos: Vec::new(),
        live_sessions: vec![SessionId::new("2c6e6f1e-2d8a-4b3a-9c2a-6a7f6f9a1b2c").unwrap()],
        session_inspection_error: None,
        memory_reviewed: true,
        closed_delivered: false,
    });

    assert!(matches!(
        verdict.blockers.as_slice(),
        [CleanupBlocker::LiveSessions { .. }]
    ));
}

#[test]
fn repo_absent_from_manifest_blocks_cleanup() {
    let mut facts = repo_facts();
    facts.in_manifest = false;
    let verdict = classify_cleanup(&CleanupFacts {
        repos: vec![facts],
        live_sessions: Vec::new(),
        session_inspection_error: None,
        memory_reviewed: false,
        closed_delivered: false,
    });
    assert_eq!(
        verdict.blockers,
        vec![CleanupBlocker::RepoAbsentFromManifest {
            repo: RepoName::new("api").unwrap(),
        }]
    );
}

#[test]
fn cleanup_preview_roundtrips_serde() {
    use camino::Utf8PathBuf;

    let preview = CleanupPreview {
        feature: FeatureName::new("checkout").unwrap(),
        branch: BranchName::new("checkout").unwrap(),
        repos: Vec::new(),
        blockers: vec![CleanupBlocker::EmptyFeature],
        paths_to_remove: vec![
            Utf8PathBuf::from("plans/checkout"),
            Utf8PathBuf::from(".ivar/features/checkout"),
        ],
        fingerprint: "sha256:1234".to_owned(),
        descendants: Vec::new(),
    };
    let serialized = serde_json::to_string(&preview).unwrap();
    let deserialized: CleanupPreview = serde_json::from_str(&serialized).unwrap();
    assert_eq!(deserialized, preview);
}

fn sample_record() -> CleanupRecord {
    CleanupRecord {
        schema_version: 1,
        feature: FeatureName::new("feature-cleanup").unwrap(),
        branch: BranchName::new("feature-cleanup").unwrap(),
        fingerprint: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
        approvals: CleanupApprovals {
            delivery: DeliveryApproval {
                approved: true,
                at: "2026-08-28T12:00:00Z".to_owned(),
            },
            documentation: Some(DocumentationApproval {
                decision: DocumentationDecision::Written,
                paths: vec![
                    Utf8PathBuf::from("docs/memory/product/003-x.md"),
                    Utf8PathBuf::from("docs/memory/update/007-y.md"),
                ],
                reason: None,
                at: "2026-08-28T12:05:00Z".to_owned(),
            }),
            teardown: TeardownApproval {
                approved: true,
                at: "2026-08-28T12:10:00Z".to_owned(),
            },
        },
        outcome: None,
    }
}

#[test]
fn cleanup_record_serde_roundtrip() {
    let record = sample_record();
    let json = serde_json::to_string(&record).unwrap();
    let deserialized: CleanupRecord = serde_json::from_str(&json).unwrap();
    assert_eq!(record, deserialized);
    assert!(record.validate().is_ok());
}

#[test]
fn cleanup_record_rejects_unsupported_schema_version() {
    let mut record = sample_record();
    record.schema_version = 3;
    let err = record.validate().unwrap_err();
    assert!(err.contains("unsupported schema_version `3`"));
}

#[test]
fn cleanup_record_documentation_written_rules() {
    let mut record = sample_record();
    record.approvals.documentation.as_mut().unwrap().paths = Vec::new();
    assert!(
        record
            .validate()
            .unwrap_err()
            .contains("requires non-empty `paths`")
    );

    let mut record = sample_record();
    record.approvals.documentation.as_mut().unwrap().reason = Some("reason".to_owned());
    assert!(
        record
            .validate()
            .unwrap_err()
            .contains("requires null `reason`")
    );
}

#[test]
fn cleanup_record_documentation_not_required_rules() {
    let mut record = sample_record();
    record.approvals.documentation.as_mut().unwrap().decision = DocumentationDecision::NotRequired;
    record.approvals.documentation.as_mut().unwrap().reason =
        Some("Internal refactoring".to_owned());
    record.approvals.documentation.as_mut().unwrap().paths = Vec::new();
    assert!(record.validate().is_ok());

    let mut record = sample_record();
    record.approvals.documentation.as_mut().unwrap().decision = DocumentationDecision::NotRequired;
    record.approvals.documentation.as_mut().unwrap().reason =
        Some("Internal refactoring".to_owned());
    record.approvals.documentation.as_mut().unwrap().paths =
        vec![Utf8PathBuf::from("docs/memory/product/003-x.md")];
    assert!(
        record
            .validate()
            .unwrap_err()
            .contains("requires empty `paths`")
    );

    let mut record = sample_record();
    record.approvals.documentation.as_mut().unwrap().decision = DocumentationDecision::NotRequired;
    record.approvals.documentation.as_mut().unwrap().reason = None;
    record.approvals.documentation.as_mut().unwrap().paths = Vec::new();
    assert!(
        record
            .validate()
            .unwrap_err()
            .contains("requires a non-empty `reason`")
    );
}

#[test]
fn cleanup_record_rejects_non_hall_relative_documentation_paths() {
    let mut record = sample_record();
    record.approvals.documentation.as_mut().unwrap().paths =
        vec![Utf8PathBuf::from("plans/x/plan.md")];
    assert!(record.validate().unwrap_err().contains("not hall-relative"));

    let mut record = sample_record();
    record.approvals.documentation.as_mut().unwrap().paths =
        vec![Utf8PathBuf::from("docs/../plans/x/plan.md")];
    assert!(record.validate().unwrap_err().contains("not hall-relative"));
}

#[test]
fn cleanup_record_rejects_populated_outcome() {
    let mut record = sample_record();
    record.outcome = Some(CleanupApplyOutcome {
        feature: FeatureName::new("feature-cleanup").unwrap(),
        branch: BranchName::new("feature-cleanup").unwrap(),
        fingerprint: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
        worktrees: Vec::new(),
        branches: Vec::new(),
        feature_removed: true,
        descendants: Vec::new(),
    });
    assert!(
        record
            .validate()
            .unwrap_err()
            .contains("outcome is already populated")
    );
}

#[test]
fn cleanup_record_rejects_unknown_fields() {
    let json = r#"{
        "schema_version": 1,
        "feature": "feature-cleanup",
        "branch": "feature-cleanup",
        "fingerprint": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "approvals": {
            "delivery": { "approved": true, "at": "2026-08-28T12:00:00Z" },
            "documentation": { "decision": "not_required", "paths": [], "reason": "internal", "at": "2026-08-28T12:05:00Z" },
            "teardown": { "approved": true, "at": "2026-08-28T12:10:00Z" }
        },
        "outcome": null,
        "unexpected_field": 123
    }"#;
    assert!(serde_json::from_str::<CleanupRecord>(json).is_err());
}

#[test]
fn cleanup_apply_outcome_deserializes_legacy_plans_removed_key() {
    let raw_json = r#"{
        "feature": "feature-cleanup",
        "branch": "feature-cleanup",
        "fingerprint": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        "worktrees": [],
        "branches": [],
        "feature_removed": true,
        "plans_removed": true
    }"#;
    let outcome: Result<CleanupApplyOutcome, _> = serde_json::from_str(raw_json);
    assert!(outcome.is_ok());
    let outcome = outcome.unwrap();
    assert!(outcome.feature_removed);

    let serialized = serde_json::to_string_pretty(&outcome).unwrap();
    assert!(!serialized.contains("plans_removed"));
    assert!(serialized.contains(r#""feature_removed": true"#));
}

#[test]
fn cleanup_record_roundtrips_serde() {
    let mut record = sample_record();
    record.outcome = Some(CleanupApplyOutcome {
        feature: FeatureName::new("feature-cleanup").unwrap(),
        branch: BranchName::new("feature-cleanup").unwrap(),
        fingerprint: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_owned(),
        worktrees: Vec::new(),
        branches: Vec::new(),
        feature_removed: true,
        descendants: Vec::new(),
    });
    let serialized = serde_json::to_string(&record).unwrap();
    let roundtripped: CleanupRecord = serde_json::from_str(&serialized).unwrap();
    assert_eq!(roundtripped, record);
}
fn facts_with(repo: CleanupRepoFacts) -> CleanupFacts {
    CleanupFacts {
        repos: vec![repo],
        live_sessions: Vec::new(),
        session_inspection_error: None,
        memory_reviewed: false,
        closed_delivered: false,
    }
}
#[test]
fn a_forge_merge_of_the_local_head_clears_unmerged_commits() {
    let mut repo = repo_facts();
    repo.unmerged_commits = Some(3);
    repo.forge_delivery = Some(ForgeDelivery::Merged);

    assert!(classify_cleanup(&facts_with(repo)).blockers.is_empty());
}

#[test]
fn an_unavailable_forge_keeps_the_blocker_and_names_the_failure() {
    let mut repo = repo_facts();
    repo.unmerged_commits = Some(3);
    repo.forge_delivery = Some(ForgeDelivery::Unavailable {
        reason: "gh: not logged in".to_owned(),
    });

    let verdict = classify_cleanup(&facts_with(repo));

    assert_eq!(
        verdict.blockers,
        vec![CleanupBlocker::UnmergedCommits {
            repo: RepoName::new("api").unwrap(),
            effective_base: BranchName::new("main").unwrap(),
            commits: 3,
            forge: Some("gh: not logged in".to_owned()),
        }]
    );
    assert!(
        verdict.blockers[0]
            .to_string()
            .contains("gh: not logged in")
    );
}

#[test]
fn a_forge_result_without_local_commits_ahead_changes_nothing() {
    let mut repo = repo_facts();
    repo.forge_delivery = Some(ForgeDelivery::NotMerged {
        number: 7,
        state: "OPEN".to_owned(),
    });

    assert!(classify_cleanup(&facts_with(repo)).blockers.is_empty());
}

#[test]
fn an_unmerged_blocker_without_forge_detail_serializes_as_before() {
    let blocker = CleanupBlocker::UnmergedCommits {
        repo: RepoName::new("api").unwrap(),
        effective_base: BranchName::new("main").unwrap(),
        commits: 1,
        forge: None,
    };

    let json = serde_json::to_string(&blocker).unwrap();

    assert_eq!(
        json,
        r#"{"kind":"unmerged_commits","repo":"api","effective_base":"main","commits":1}"#
    );
    assert_eq!(
        serde_json::from_str::<CleanupBlocker>(&json).unwrap(),
        blocker
    );
}

#[test]
fn a_forge_that_lists_no_pull_request_names_that_in_the_blocker() {
    let mut repo = repo_facts();
    repo.unmerged_commits = Some(3);
    repo.forge_delivery = Some(ForgeDelivery::NoPullRequest);

    let verdict = classify_cleanup(&facts_with(repo));

    let detail = verdict.blockers[0].to_string();
    assert!(detail.contains("no pull request"), "{detail}");
}

#[test]
fn a_pull_request_that_merged_another_head_is_named_by_number() {
    let mut repo = repo_facts();
    repo.unmerged_commits = Some(3);
    repo.forge_delivery = Some(ForgeDelivery::MergedOtherHead { number: 7 });

    let verdict = classify_cleanup(&facts_with(repo));

    let detail = verdict.blockers[0].to_string();
    assert!(detail.contains("#7"), "{detail}");
    assert!(detail.contains("other than"), "{detail}");
}

#[test]
fn descendant_classifier_matrix() {
    let clean_repo = repo_facts();
    let dirty_repo = CleanupRepoFacts {
        dirty_worktree: Some(true),
        ..repo_facts()
    };
    let inspection_err_repo = CleanupRepoFacts {
        inspection_error: Some("git timeout".to_owned()),
        ..repo_facts()
    };

    // Integrated and Abandoned are eligible
    let integrated_verdict = classify_descendant_cleanup(&CleanupDescendantFacts {
        state: FeatureIntegrationState::Integrated,
        repos: vec![clean_repo.clone()],
        live_sessions: Vec::new(),
        session_inspection_error: None,
    });
    assert!(integrated_verdict.blockers.is_empty());

    let abandoned_verdict = classify_descendant_cleanup(&CleanupDescendantFacts {
        state: FeatureIntegrationState::Abandoned,
        repos: vec![clean_repo.clone()],
        live_sessions: Vec::new(),
        session_inspection_error: None,
    });
    assert!(abandoned_verdict.blockers.is_empty());

    // Active, Failed, Stale, Delivered produce NotIntegrated blocker
    for state in [
        FeatureIntegrationState::Active,
        FeatureIntegrationState::Failed,
        FeatureIntegrationState::Stale,
        FeatureIntegrationState::Delivered,
    ] {
        let verdict = classify_descendant_cleanup(&CleanupDescendantFacts {
            state,
            repos: vec![clean_repo.clone()],
            live_sessions: Vec::new(),
            session_inspection_error: None,
        });
        assert_eq!(
            verdict.blockers,
            vec![CleanupBlocker::NotIntegrated { state }]
        );
    }

    // Live sessions, session error, dirty worktree, inspection error are collected
    let complex_verdict = classify_descendant_cleanup(&CleanupDescendantFacts {
        state: FeatureIntegrationState::Active,
        repos: vec![dirty_repo, inspection_err_repo],
        live_sessions: vec![SessionId::new("2c6e6f1e-2d8a-4b3a-9c2a-6a7f6f9a1b2c").unwrap()],
        session_inspection_error: Some("daemon down".to_owned()),
    });
    assert_eq!(complex_verdict.blockers.len(), 5);
    assert!(
        complex_verdict
            .blockers
            .contains(&CleanupBlocker::NotIntegrated {
                state: FeatureIntegrationState::Active
            })
    );
    assert!(
        complex_verdict
            .blockers
            .iter()
            .any(|b| matches!(b, CleanupBlocker::LiveSessions { .. }))
    );
    assert!(
        complex_verdict
            .blockers
            .contains(&CleanupBlocker::SessionInspectionFailed {
                error: "daemon down".to_owned()
            })
    );
    assert!(
        complex_verdict
            .blockers
            .contains(&CleanupBlocker::DirtyWorktree {
                repo: RepoName::new("api").unwrap()
            })
    );
    assert!(
        complex_verdict
            .blockers
            .contains(&CleanupBlocker::RepositoryInspectionFailed {
                repo: RepoName::new("api").unwrap(),
                error: "git timeout".to_owned()
            })
    );
}

#[test]
fn leaf_cleanup_preview_and_apply_outcome_serialization_stability() {
    let preview = CleanupPreview {
        feature: FeatureName::new("leaf").unwrap(),
        branch: BranchName::new("leaf").unwrap(),
        repos: Vec::new(),
        blockers: Vec::new(),
        paths_to_remove: Vec::new(),
        fingerprint: "hash123".to_owned(),
        descendants: Vec::new(),
    };
    let serialized_preview = serde_json::to_string(&preview).unwrap();
    assert!(!serialized_preview.contains("descendants"));

    let outcome = CleanupApplyOutcome {
        feature: FeatureName::new("leaf").unwrap(),
        branch: BranchName::new("leaf").unwrap(),
        fingerprint: "hash123".to_owned(),
        worktrees: Vec::new(),
        branches: Vec::new(),
        feature_removed: true,
        descendants: Vec::new(),
    };
    let serialized_outcome = serde_json::to_string(&outcome).unwrap();
    assert!(!serialized_outcome.contains("descendants"));

    // Deserialization of record JSON without descendants into CleanupApplyOutcome works
    let json_without_descendants = r#"{
        "feature": "leaf",
        "branch": "leaf",
        "fingerprint": "hash123",
        "worktrees": [],
        "branches": [],
        "feature_removed": true
    }"#;
    let parsed_outcome: CleanupApplyOutcome =
        serde_json::from_str(json_without_descendants).unwrap();
    assert_eq!(parsed_outcome.descendants, Vec::new());
}

#[test]
fn preview_has_blockers_checks_root_and_descendants() {
    let mut preview = CleanupPreview {
        feature: FeatureName::new("root").unwrap(),
        branch: BranchName::new("root").unwrap(),
        repos: Vec::new(),
        blockers: Vec::new(),
        paths_to_remove: Vec::new(),
        fingerprint: "hash".to_owned(),
        descendants: Vec::new(),
    };
    assert!(!preview.has_blockers());

    preview.blockers.push(CleanupBlocker::EmptyFeature);
    assert!(preview.has_blockers());

    preview.blockers.clear();
    preview.descendants.push(CleanupDescendant {
        feature: FeatureName::new("child").unwrap(),
        branch: BranchName::new("child").unwrap(),
        parent: FeatureName::new("root").unwrap(),
        depth: 1,
        state: FeatureIntegrationState::Active,
        repos: Vec::new(),
        blockers: vec![CleanupBlocker::NotIntegrated {
            state: FeatureIntegrationState::Active,
        }],
        paths_to_remove: Vec::new(),
    });
    assert!(preview.has_blockers());
}

#[test]
fn cleanup_domain_sources_fit_the_commit_hook_limit() {
    for rel in [
        "src/domain/feature/cleanup.rs",
        "src/domain/feature/cleanup/approvals.rs",
    ] {
        let path = format!("{}/{rel}", env!("CARGO_MANIFEST_DIR"));
        let bytes = std::fs::metadata(&path).unwrap().len();
        assert!(bytes < 20_000, "{rel} is {bytes} bytes");
    }
}
