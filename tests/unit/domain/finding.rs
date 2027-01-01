#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;

/// Every code `ivar doctor` emits, with the severity it must have. A new code
/// is added here on purpose, or the scan below fails.
const TABLE: &[(&str, Severity)] = &[
    ("agent.catchup_stamp_missing", Severity::Error),
    ("agent.docker_missing", Severity::Error),
    ("agent.docker_rootful", Severity::Warning),
    ("agent.docker_unreachable", Severity::Error),
    ("agent.landlock_unavailable", Severity::Error),
    ("agent.linger_disabled", Severity::Error),
    ("agent.systemd_user_missing", Severity::Error),
    ("agent.tool_missing", Severity::Error),
    ("agent.unsupported_platform", Severity::Warning),
    ("automation.artifact_missing", Severity::Error),
    ("codex.hall_untrusted", Severity::Error),
    ("context.gateway_missing", Severity::Info),
    ("codex.trust_unverified", Severity::Warning),
    ("codex.guard_untrusted", Severity::Warning),
    ("execute.run_orphaned", Severity::Error),
    ("feature.branch_shared", Severity::Error),
    ("feature.promotion_failed", Severity::Error),
    ("feature.promotion_worktree_missing", Severity::Error),
    ("feature.record_unreadable", Severity::Error),
    ("graph.db_missing", Severity::Error),
    ("graph.hall_paths_unset", Severity::Error),
    ("graph.layer_orphaned", Severity::Error),
    ("graph.open_failed", Severity::Error),
    ("graph.repo_incomplete", Severity::Warning),
    ("graph.repo_not_in_manifest", Severity::Error),
    ("graph.repo_stale", Severity::Warning),
    ("graph.schema_mismatch", Severity::Error),
    ("graph.watch_catchup_pending", Severity::Warning),
    ("graph.watch_scope_failed", Severity::Error),
    ("graph.watch_scope_orphaned", Severity::Error),
    ("hall.sync_diverged", Severity::Error),
    ("hall.sync_in_progress", Severity::Warning),
    ("hall.sync_unpushed", Severity::Warning),
    ("hall.working_docs_legacy_location", Severity::Warning),
    ("instructions.alias_broken", Severity::Error),
    ("instructions.alias_missing", Severity::Error),
    ("instructions.alias_regular", Severity::Error),
    ("instructions.alias_wrong_target", Severity::Error),
    ("instructions.canonical_missing", Severity::Error),
    ("instructions.canonical_not_regular", Severity::Error),
    ("instructions.disabled_alias_present", Severity::Error),
    ("instructions.inspect_failed", Severity::Error),
    ("instructions.managed_block_missing", Severity::Error),
    ("instructions.alias_generated_stale", Severity::Warning),
    ("instructions.filtering_unavailable", Severity::Info),
    ("instructions.managed_block_stale", Severity::Warning),
    ("integrate.staging_stale", Severity::Warning),
    ("mcp.auth_missing", Severity::Error),
    ("mcp.token_unreadable", Severity::Error),
    ("mcp.legacy_name", Severity::Warning),
    ("mcp.provider_config_stale", Severity::Warning),
    ("memory.consolidate_failed", Severity::Error),
    ("memory.db_corrupt", Severity::Error),
    ("memory.db_missing", Severity::Error),
    ("memory.db_not_checked", Severity::Info),
    ("memory.db_polluted", Severity::Error),
    ("memory.drain_failed", Severity::Error),
    ("memory.fts_corrupt", Severity::Error),
    ("memory.index_failed", Severity::Error),
    ("memory.legacy_docs", Severity::Warning),
    ("memory.legacy_hall_index", Severity::Warning),
    ("memory.page_field_unknown", Severity::Error),
    ("memory.page_invalid", Severity::Error),
    ("memory.page_kind_unknown", Severity::Error),
    ("memory.page_misplaced", Severity::Error),
    ("memory.page_uncommitted", Severity::Warning),
    ("memory.retention_overdue", Severity::Warning),
    ("memory.schema_newer", Severity::Error),
    ("memory.split_busy", Severity::Error),
    ("memory.split_failed", Severity::Error),
    ("memory.spool_dropped", Severity::Error),
    ("memory.spool_orphan", Severity::Error),
    ("memory.sweep_failed", Severity::Error),
    ("provider.capture_hook_missing", Severity::Error),
    ("provider.command_missing", Severity::Error),
    ("provider.command_modified", Severity::Warning),
    ("provider.command_stale", Severity::Warning),
    ("provider.commands_inspect_failed", Severity::Error),
    ("provider.legacy_command_modified", Severity::Warning),
    ("provider.skill_missing", Severity::Error),
    ("provider.skill_modified", Severity::Warning),
    ("provider.skill_obsolete", Severity::Error),
    ("provider.skill_stale", Severity::Warning),
    ("provider.skills_inspect_failed", Severity::Error),
    ("repo.bare_missing", Severity::Error),
    ("repo.bare_occupied", Severity::Error),
    ("repo.undeclared_clone", Severity::Warning),
    ("repo.worktree_list_failed", Severity::Error),
    ("repo.worktree_missing", Severity::Error),
    ("repo.worktree_occupied", Severity::Error),
    ("repo.worktree_orphaned", Severity::Error),
    ("repo.worktree_unregistered", Severity::Error),
    ("script.bad_env_name", Severity::Error),
    ("script.bad_name", Severity::Error),
    ("script.duplicate_field", Severity::Error),
    ("script.missing_description", Severity::Error),
    ("script.missing_usage", Severity::Error),
    ("script.secret_file", Severity::Error),
    ("script.secret_found", Severity::Error),
    ("script.unreadable", Severity::Error),
    ("script.unsupported_extension", Severity::Error),
    ("skill.collision", Severity::Error),
    ("skill.duplicate_name", Severity::Warning),
    ("skill.global.changed", Severity::Warning),
    ("skill.global.unreadable", Severity::Warning),
    ("skill.global.unpinned", Severity::Warning),
    ("skill.global.not_downloaded", Severity::Warning),
    ("skill.global.name_taken", Severity::Warning),
    ("skill.global.instructions_taken", Severity::Warning),
    ("skill.global.instructions_profile", Severity::Warning),
    ("skill.global.link_stale", Severity::Warning),
    ("skill.global.nested_repository", Severity::Warning),
    ("skill.global.repository_busy", Severity::Warning),
    ("skill.global.unsafe_link", Severity::Error),
    ("skill.global.folder_failed", Severity::Error),
    ("skill.global.instructions_unsafe", Severity::Error),
    ("skill.global.instructions_unchecked", Severity::Error),
    ("skill.global.instructions_hidden", Severity::Warning),
    ("skill.global.instructions_failed", Severity::Error),
    ("skill.global.download_unreadable", Severity::Error),
    ("skill.inspect_failed", Severity::Error),
    ("skill.repo_prefixed", Severity::Info),
    ("skill.repo_skipped", Severity::Error),
    ("skill.root_link_stale", Severity::Error),
    ("skill.root_link_unmanaged", Severity::Warning),
    ("skill.root_link_missing", Severity::Warning),
    ("skill.root_copy_outdated", Severity::Warning),
    ("skill.unknown_repo", Severity::Error),
    ("skill.unreadable", Severity::Error),
    ("context.budget", Severity::Warning),
    ("context.conflict", Severity::Warning),
    ("context.scope_too_broad", Severity::Warning),
    ("context.stale_semantic", Severity::Warning),
    ("context.budget_invalid", Severity::Error),
    ("context.data_imperative", Severity::Warning),
    ("context.duplicate", Severity::Warning),
    ("context.near_duplicate", Severity::Info),
    ("context.generated_drift", Severity::Warning),
    ("context.measurement_gap", Severity::Info),
    ("context.pricing_stale", Severity::Info),
    ("context.reference_broken", Severity::Error),
    ("context.scope_overlap", Severity::Info),
    ("context.size", Severity::Error),
    ("context.suppression_invalid", Severity::Error),
    ("context.suppression_unused", Severity::Warning),
    ("context.unused", Severity::Info),
    ("context.skill_format", Severity::Info),
    ("context.skill_directory", Severity::Info),
    ("context.skill_collision", Severity::Info),
    ("context.skill_budget", Severity::Info),
    ("context.skill_generic", Severity::Warning),
    ("context.skill_ambiguous", Severity::Warning),
    ("context.skill_hidden_task", Severity::Warning),
    ("context.skill_description", Severity::Warning),
    ("context.skill_overlap", Severity::Warning),
    ("context.capture_proxy_down", Severity::Error),
    ("context.symlink_outside", Severity::Error),
    ("t3.binary_missing", Severity::Error),
    ("t3.server_unreachable", Severity::Error),
    ("t3.version_unsupported", Severity::Error),
];

#[test]
fn every_doctor_code_has_the_severity_the_table_says() {
    for (code, severity) in TABLE {
        assert_eq!(severity_of(code), *severity, "{code}");
        assert_eq!(
            Finding::new(code_static(code), "s", "m", "f").severity,
            *severity
        );
    }
}

fn code_static(code: &str) -> &'static str {
    Box::leak(code.to_owned().into_boxed_str())
}

#[test]
fn the_non_error_list_holds_exactly_the_table_entries_that_are_not_errors() {
    let mut listed: Vec<&str> = non_error_codes().iter().map(|(code, _)| *code).collect();
    let mut expected: Vec<&str> = TABLE
        .iter()
        .filter(|(_, severity)| *severity != Severity::Error)
        .map(|(code, _)| *code)
        .collect();
    listed.sort_unstable();
    expected.sort_unstable();
    assert_eq!(listed, expected);
}

#[test]
fn a_code_nobody_chose_a_severity_for_is_an_error() {
    assert_eq!(severity_of("nobody.chose_this"), Severity::Error);
}

/// A new code in a doctor check cannot land without a row in [`TABLE`]: every
/// dotted code literal in the doctor sources must be there.
#[test]
fn every_code_literal_in_the_doctor_sources_is_in_the_table() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![
        root.join("action/hall/doctor.rs"),
        root.join("action/agent/requirements.rs"),
        root.join("action/skill/doctor.rs"),
        root.join("action/global/issue.rs"),
        root.join("domain/script.rs"),
    ];
    for entry in std::fs::read_dir(root.join("action/hall/doctor")).unwrap() {
        files.push(entry.unwrap().path());
    }
    let literal = regex::Regex::new(
        r#""((?:agent|automation|codex|context|execute|feature|graph|hall|instructions|integrate|mcp|memory|provider|repo|script|skill|t3)(?:\.[a-z_]+)+)""#,
    )
    .unwrap();
    // Literals that are file names or fix-action ids, not finding codes.
    let not_codes = [
        "graph.db",
        "context.gateway",
        "memory.db",
        "graph.paths",
        "memory.capture",
        "skill.sync",
        "skill.rename_one",
        "skill.fix_repos",
        "skill.rename_repo_skill",
        "context.skill_",
    ];
    let mut missing = Vec::new();
    for file in files {
        let source = std::fs::read_to_string(&file).unwrap();
        for found in literal.captures_iter(&source) {
            let code = &found[1];
            if !not_codes.contains(&code) && !TABLE.iter().any(|(known, _)| *known == code) {
                missing.push(format!("{}: {code}", file.display()));
            }
        }
    }
    assert!(
        missing.is_empty(),
        "codes with no severity in the table: {missing:#?}"
    );
}

fn finding(severity: Severity) -> Finding {
    Finding::with_severity(severity, "x.y", "s", "m", "f")
}

#[test]
fn an_error_exits_one_and_warnings_and_info_exit_zero() {
    assert_eq!(Summary::of(&[]).exit_code(false), 0);
    assert_eq!(Summary::of(&[finding(Severity::Error)]).exit_code(false), 1);
    let soft = [finding(Severity::Warning), finding(Severity::Info)];
    assert_eq!(Summary::of(&soft).exit_code(false), 0);
}

#[test]
fn strict_makes_a_warning_exit_one_but_not_info() {
    assert_eq!(
        Summary::of(&[finding(Severity::Warning)]).exit_code(true),
        1
    );
    assert_eq!(Summary::of(&[finding(Severity::Info)]).exit_code(true), 0);
}

#[test]
fn the_summary_counts_each_severity() {
    let all = [
        finding(Severity::Error),
        finding(Severity::Error),
        finding(Severity::Warning),
        finding(Severity::Info),
    ];
    let summary = Summary::of(&all);
    assert_eq!((summary.error, summary.warning, summary.info), (2, 1, 1));
}

#[test]
fn json_tells_severity_and_evidence_method_apart() {
    let mut estimate = finding(Severity::Warning);
    estimate.evidence = Some(Evidence {
        method: EvidenceMethod::Estimate,
        numbers: BTreeMap::from([("bytes".to_owned(), 10)]),
        ids: vec!["a".to_owned()],
    });
    let mut unknown = finding(Severity::Info);
    unknown.evidence = Some(Evidence {
        method: EvidenceMethod::Unknown,
        numbers: BTreeMap::new(),
        ids: Vec::new(),
    });
    let estimate = serde_json::to_value(&estimate).unwrap();
    let unknown = serde_json::to_value(&unknown).unwrap();
    assert_eq!(estimate["severity"], "warning");
    assert_eq!(estimate["evidence"]["method"], "estimate");
    assert_eq!(estimate["evidence"]["numbers"]["bytes"], 10);
    assert_eq!(unknown["severity"], "info");
    assert_eq!(unknown["evidence"]["method"], "unknown");
    assert_eq!(
        serde_json::to_value(finding(Severity::Error)).unwrap()["evidence"],
        serde_json::Value::Null
    );
    assert_eq!(estimate["suppressible"], false);
    assert_eq!(estimate["fix"]["action"], "f");
}

#[test]
fn confidence_is_left_out_of_the_json_unless_a_finding_has_one() {
    let plain = serde_json::to_value(Finding::new("context.size", "s", "m", "f")).unwrap();
    assert!(plain.get("confidence").is_none());
    let semantic = Finding::new("context.conflict", "s", "m", "f").with_confidence(Confidence::Low);
    assert!(semantic.is_hypothesis());
    assert_eq!(
        serde_json::to_value(&semantic).unwrap()["confidence"],
        "low"
    );
}
