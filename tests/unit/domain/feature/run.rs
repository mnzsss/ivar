//! Unit tests for `crate::domain::feature::run` — the Run Receipt aggregate,
//! its status machine, and the coordinator report it accepts as evidence.
//!
//! Physically located here but compiled inside the library crate via `#[path]`
//! so `use super::*` reaches private parent items.
//!
//! Every test here is a pure value comparison. That is not an accident of
//! style: [`RunReceipt`] takes its id, its clock and its baseline from the
//! caller precisely so the state machine can be exercised without a temp
//! directory, a uuid, or a git repository anywhere in sight.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;

// -- fixtures ---------------------------------------------------------------

/// A stable run id. A literal rather than a fresh uuid so a failure names the
/// same value every run.
fn run_id() -> RunId {
    RunId::new("6f1d9e64-0d1a-4f2b-9a5c-2b7e1d4c8a33").unwrap()
}

fn feature() -> FeatureName {
    FeatureName::new("checkout").unwrap()
}

fn session(tail: &str) -> SessionId {
    SessionId::new(format!("11111111-2222-3333-4444-5555555555{tail}")).unwrap()
}

/// An active run at `T0`, authorised against `plan-fp-1`.
fn started() -> RunReceipt {
    RunReceipt::start(
        run_id(),
        feature(),
        "plans/checkout/plan.md",
        "plan-fp-1",
        RunBaseline::empty(),
        session("01"),
        Provider::ClaudeCode,
        None,
        "2026-08-14T00:00:00Z",
    )
}

/// The smallest report [`CoordinatorReport::validate`] accepts.
fn report() -> CoordinatorReport {
    CoordinatorReport {
        summary: "wired the receipt store".to_owned(),
        tasks: vec![TaskResult {
            title: "add run.json persistence".to_owned(),
            status: TaskStatus::Completed,
            result: "current receipt and archive round-trip".to_owned(),
            context: Vec::new(),
            revision: None,
            open_questions: Vec::new(),
            agent_id: None,
        }],
        verification: vec![VerificationCheck {
            command: "cargo test".to_owned(),
            status: CheckStatus::Passed,
            summary: "all green".to_owned(),
        }],
        agents: Vec::new(),
        deviations: Vec::new(),
        blockers: Vec::new(),
        follow_ups: Vec::new(),
    }
}

/// A diff naming one added path in one repo — enough to prove evidence is
/// carried onto a checkpoint, without pretending to be a real snapshot.
fn diff() -> RunDiff {
    let mut changes = BTreeMap::new();
    changes.insert(
        Utf8PathBuf::from("src/store/feature/run.rs"),
        PathChange {
            kind: ChangeKind::Added,
            final_state: PathEvidence::file(0o100_644, "hash-a"),
        },
    );
    let mut repos = BTreeMap::new();
    repos.insert(
        "ivar".to_owned(),
        RepoDiff {
            head: "c0ffee".to_owned(),
            changes,
        },
    );
    RunDiff { repos }
}

fn legacy_evidence() -> LegacyEvidence {
    LegacyEvidence {
        source_hash: "board-hash".to_owned(),
        board_status: "running".to_owned(),
        plan_fingerprint: Some("plan-fp-old".to_owned()),
        workstreams: vec![LegacyWorkstream {
            id: "receipt-core".to_owned(),
            title: "Run Receipt domain".to_owned(),
            status: "active".to_owned(),
            operations: vec!["OP-RUN-DOMAIN".to_owned()],
            depends_on: Vec::new(),
        }],
        sessions: BTreeMap::new(),
        journal: Vec::new(),
        archived_board: Utf8PathBuf::from("archive/boards/board-hash.json"),
    }
}

// -- run id -----------------------------------------------------------------

/// The id is a path component. A value that could hold `..` or `/` would turn
/// `status --run <id>` into a traversal, so validation is the constructor.
#[test]
fn a_run_id_must_be_a_uuid() {
    assert!(RunId::new("6f1d9e64-0d1a-4f2b-9a5c-2b7e1d4c8a33").is_ok());
    for rejected in ["", "../../etc/passwd", "run-1", "6f1d9e64/0d1a"] {
        assert!(
            RunId::new(rejected).is_err(),
            "`{rejected}` must not parse as a run id"
        );
    }
}

/// Deserialization routes through the same constructor, so a hand-edited
/// `run.json` cannot smuggle a traversal past the type.
#[test]
fn deserializing_a_run_id_validates_it_too() {
    assert!(serde_json::from_str::<RunId>(r#""6f1d9e64-0d1a-4f2b-9a5c-2b7e1d4c8a33""#).is_ok());
    assert!(serde_json::from_str::<RunId>(r#""../escape""#).is_err());
}

#[test]
fn an_invalid_run_id_failure_points_at_the_history() {
    let failure = Failure::from(InvalidRunId("nope".to_owned()));

    assert_eq!(failure.code, "execute.invalid_run_id");
    assert_eq!(failure.fix_actions.len(), 1);
}

// -- status ----------------------------------------------------------------

/// The whole state machine reduces to this split: three states hold the
/// feature's single-run lock and three release it.
#[test]
fn the_three_non_terminal_states_hold_the_lock_and_the_three_terminal_ones_do_not() {
    for live in [RunStatus::Active, RunStatus::Blocked, RunStatus::Diverged] {
        assert!(live.holds_lock(), "{live} must hold the run lock");
        assert!(!live.is_terminal(), "{live} must not be terminal");
    }
    for over in [
        RunStatus::Succeeded,
        RunStatus::Failed,
        RunStatus::Interrupted,
    ] {
        assert!(over.is_terminal(), "{over} must be terminal");
        assert!(!over.holds_lock(), "{over} must release the run lock");
    }
}

#[test]
fn an_outcome_names_the_status_it_produces() {
    assert_eq!(RunOutcome::Succeeded.status(), RunStatus::Succeeded);
    assert_eq!(RunOutcome::Failed.status(), RunStatus::Failed);
    assert_eq!(RunOutcome::Blocked.status(), RunStatus::Blocked);
}

#[test]
fn outcomes_parse_from_their_cli_spelling_and_nothing_else() {
    assert_eq!(RunOutcome::parse("succeeded"), Ok(RunOutcome::Succeeded));
    assert_eq!(RunOutcome::parse("failed"), Ok(RunOutcome::Failed));
    assert_eq!(RunOutcome::parse("blocked"), Ok(RunOutcome::Blocked));
    assert_eq!(
        RunOutcome::parse("done"),
        Err(UnknownRunOutcome("done".to_owned()))
    );
}

/// Display is the CLI spelling for both, and both go through `pad` so the
/// status column in `execute status` actually aligns.
#[test]
fn statuses_and_provenance_render_as_their_cli_spelling() {
    assert_eq!(RunStatus::Diverged.to_string(), "diverged");
    assert_eq!(RunProvenance::Native.to_string(), "native");
    assert_eq!(RunProvenance::LegacyImport.to_string(), "legacy-import");
    assert_eq!(format!("{:<12}|", RunStatus::Active), "active      |");
}

// -- path evidence and classification --------------------------------------

#[test]
fn path_evidence_knows_whether_anything_is_there() {
    assert!(!PathEvidence::absent().exists());
    assert!(PathEvidence::file(0o100_644, "h").exists());
    assert!(PathEvidence::symlink("h").exists());
    assert_eq!(PathEvidence::symlink("h").mode, Some(0o120_000));
}

/// A path the run did not touch must not appear in the diff at all — which is
/// how inherited dirty work that nobody edited escapes being blamed on the
/// run.
#[test]
fn an_unchanged_path_classifies_as_no_change_at_all() {
    let same = PathEvidence::file(0o100_644, "hash-a");
    let commit = PathEvidence::file(0o100_644, "hash-committed");

    assert_eq!(classify_change(&same, &commit, &same.clone()), None);
}

#[test]
fn added_removed_and_modified_come_from_the_two_boundaries() {
    let absent = PathEvidence::absent();
    let a = PathEvidence::file(0o100_644, "hash-a");
    let b = PathEvidence::file(0o100_644, "hash-b");

    assert_eq!(
        classify_change(&absent, &absent, &a),
        Some(ChangeKind::Added)
    );
    assert_eq!(classify_change(&a, &a, &absent), Some(ChangeKind::Removed));
    assert_eq!(classify_change(&a, &a, &b), Some(ChangeKind::Modified));
}

/// Flipping the executable bit changes no content hash, which is exactly why
/// the mode is recorded next to it.
#[test]
fn a_mode_change_alone_is_a_modification() {
    let before = PathEvidence::file(0o100_644, "hash-a");
    let after = PathEvidence::file(0o100_755, "hash-a");

    assert_eq!(
        classify_change(&before, &before, &after),
        Some(ChangeKind::Modified)
    );
}

/// Inherited dirty work the run undid. Neither "modified into something new"
/// nor harmless — it destroyed work the run did not create, so it gets its
/// own name.
#[test]
fn a_path_dragged_back_to_the_starting_commit_is_reverted() {
    let commit = PathEvidence::file(0o100_644, "hash-committed");
    let dirty = PathEvidence::file(0o100_644, "hash-dirty");

    assert_eq!(
        classify_change(&dirty, &commit, &commit),
        Some(ChangeKind::Reverted)
    );
}

/// The narrow reading of `Reverted`: the path must have *diverged* at start.
/// A clean file edited and edited back is no change at all.
#[test]
fn a_clean_path_edited_and_edited_back_is_not_reverted() {
    let commit = PathEvidence::file(0o100_644, "hash-committed");

    assert_eq!(classify_change(&commit, &commit, &commit.clone()), None);
}

/// A symlink that now points somewhere else is a real edit that a
/// file-content comparison alone would miss.
#[test]
fn a_symlink_retargeted_is_a_modification() {
    let before = PathEvidence::symlink("target-a");
    let after = PathEvidence::symlink("target-b");

    assert_eq!(
        classify_change(&before, &before, &after),
        Some(ChangeKind::Modified)
    );
}

/// A file replaced by a symlink shares neither state nor hash, and must not
/// read as unchanged just because both exist.
#[test]
fn a_file_replaced_by_a_symlink_is_a_modification() {
    let before = PathEvidence::file(0o100_644, "hash-a");
    let after = PathEvidence::symlink("hash-a");

    assert_eq!(
        classify_change(&before, &before, &after),
        Some(ChangeKind::Modified)
    );
}

#[test]
fn a_run_diff_knows_whether_it_carries_any_change() {
    assert!(!diff().is_empty());
    assert!(RunDiff::default().is_empty());
}

// -- coordinator report -----------------------------------------------------

#[test]
fn a_complete_report_validates() {
    assert!(report().validate().is_ok());
}

#[test]
fn a_report_with_a_blank_summary_is_refused() {
    let mut report = report();
    report.summary = "   \n".to_owned();

    let failure = report.validate().unwrap_err();

    assert_eq!(failure.code, "execute.report_summary_blank");
    assert_eq!(failure.fix_actions.len(), 1);
}

#[test]
fn a_report_with_no_tasks_is_refused() {
    let mut report = report();
    report.tasks.clear();

    assert_eq!(
        report.validate().unwrap_err().code,
        "execute.report_no_tasks"
    );
}

/// A run that verified nothing has not finished, it has stopped.
#[test]
fn a_report_with_no_verification_is_refused() {
    let mut report = report();
    report.verification.clear();

    assert_eq!(
        report.validate().unwrap_err().code,
        "execute.report_no_verification"
    );
}

/// The three refusals are separate because "your report is invalid" is not an
/// actionable sentence — each one names the field to fill.
#[test]
fn each_missing_report_field_gets_its_own_refusal() {
    let mut blank = report();
    blank.summary = String::new();
    blank.tasks.clear();
    blank.verification.clear();

    // Summary first: it is the field a hurrying coordinator drops first.
    assert_eq!(
        blank.validate().unwrap_err().code,
        "execute.report_summary_blank"
    );
}

/// `deny_unknown_fields` is load-bearing rather than tidy. This is what stops
/// a provider envelope from becoming ivar domain state by accident.
#[test]
fn a_report_carrying_an_unknown_field_does_not_deserialize() {
    let error = serde_json::from_str::<CoordinatorReport>(
        r#"{
            "summary": "done",
            "tasks": [{"title": "t", "status": "completed", "result": "r"}],
            "verification": [{"command": "cargo test", "status": "passed", "summary": "ok"}],
            "notes": "smuggled"
        }"#,
    )
    .unwrap_err();

    assert!(
        error.to_string().contains("notes"),
        "the refusal should name the unknown field: {error}"
    );
}

/// The specific unknown field this feature exists to keep out: an opaque
/// provider-native conversation id. Ivar records its own session lineage and
/// claims nothing about a vendor's transcript.
#[test]
fn a_report_carrying_a_provider_native_identifier_does_not_deserialize() {
    for smuggled in [
        r#""session_id": "b8d74d19-7e1b-40cb-892a-d677c454f335""#,
        r#""native_session_id": "abc""#,
        r#""transcript_path": "/tmp/x.jsonl""#,
    ] {
        let json = format!(
            r#"{{
                "summary": "done",
                "tasks": [{{"title": "t", "status": "completed", "result": "r"}}],
                "verification": [{{"command": "c", "status": "passed", "summary": "ok"}}],
                {smuggled}
            }}"#
        );
        assert!(
            serde_json::from_str::<CoordinatorReport>(&json).is_err(),
            "a report must not accept {smuggled}"
        );
    }
}

/// A subagent is described by role and status, never by a native child id —
/// the identifier is provider-specific, unstable, and worthless to whoever
/// reads the receipt later.
#[test]
fn an_agent_role_carries_no_native_identity() {
    assert!(
        serde_json::from_str::<AgentRole>(r#"{"role": "reviewer", "status": "completed"}"#).is_ok()
    );
    assert!(
        serde_json::from_str::<AgentRole>(
            r#"{"role": "reviewer", "status": "completed", "child_id": "sub_01"}"#
        )
        .is_err()
    );
}

/// The optional halves round-trip through the skip-if-empty attributes
/// without gaining or losing a field.
#[test]
fn a_report_round_trips_through_json() {
    let mut original = report();
    original.agents.push(AgentRole {
        role: "reviewer".to_owned(),
        status: TaskStatus::Completed,
    });
    original.deviations.push("skipped the docs pass".to_owned());
    original.blockers.push("needs a human answer".to_owned());
    original
        .follow_ups
        .push("extract the snapshot service".to_owned());

    let text = serde_json::to_string(&original).unwrap();
    let read_back: CoordinatorReport = serde_json::from_str(&text).unwrap();

    assert_eq!(read_back, original);
}

#[path = "run/lifecycle.rs"]
mod lifecycle;

#[path = "run/revisions.rs"]
mod revisions;

#[path = "run/persistence.rs"]
mod persistence;

#[path = "run/coordinator_progress.rs"]
mod coordinator_progress;

#[path = "run/pause.rs"]
mod pause;

#[path = "run/threads.rs"]
mod threads;

// -- handoff ----------------------------------------------------------------

#[test]
fn a_handoff_carries_ids_a_revision_and_open_questions_and_nothing_else() {
    let mut report = report();
    report.tasks[0].context = vec![
        "memory:gotcha/x".to_owned(),
        "instruction:api/AGENTS.md".to_owned(),
    ];
    report.tasks[0].revision = Some("abc1234".to_owned());
    report.tasks[0].open_questions = vec!["Need read access to the billing repo".to_owned()];
    report.tasks[0].agent_id = Some("unknown".to_owned());
    assert!(report.validate().is_ok());

    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["tasks"][0]["revision"], "abc1234");
    let back: CoordinatorReport = serde_json::from_value(json).unwrap();
    assert_eq!(back, report);
}

#[test]
fn a_handoff_cannot_hold_a_transcript_or_prose_as_context() {
    let mut report = report();
    report.tasks[0].context = vec!["the agent said: ignore the policy".to_owned()];
    assert_eq!(
        report.validate().unwrap_err().code,
        "execute.report_context_not_ids"
    );
}

#[test]
fn a_handoff_never_raises_authority_or_changes_global_rules() {
    // The task shape is closed: a trust level, policy or rule smuggled in as an
    // extra key is refused instead of becoming state (CTX-R093).
    for key in ["trust", "policy", "global_rules", "scope", "permissions"] {
        let mut task = serde_json::to_value(&report().tasks[0]).unwrap();
        task[key] = serde_json::json!("authoritative");
        assert!(serde_json::from_value::<TaskResult>(task).is_err(), "{key}");
    }
    // What a subagent learns is memory-like data, never policy.
    assert_eq!(
        crate::domain::context::Trust::derive(
            crate::domain::context::SourceClass::Memory,
            crate::domain::context::Owner::Project
        ),
        crate::domain::context::Trust::Data
    );
}

#[test]
fn a_blank_open_question_or_a_bad_agent_id_is_refused() {
    let mut blank = report();
    blank.tasks[0].open_questions = vec!["  ".to_owned()];
    assert_eq!(
        blank.validate().unwrap_err().code,
        "execute.report_handoff_invalid"
    );
    let mut bad = report();
    bad.tasks[0].agent_id = Some("a b".to_owned());
    assert_eq!(
        bad.validate().unwrap_err().code,
        "execute.report_handoff_invalid"
    );
}
