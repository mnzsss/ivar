#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::action::feature::create::{self as feature_create, CreateInput as FeatureCreateInput};
use crate::action::hall::{self, InitInput};
use crate::action::plan::approve::{self, ApproveInput};
use crate::domain::feature::{
    CheckStatus, CoordinatorReport, RunBaseline, RunId, RunOutcome, RunProvenance, RunStatus,
    TaskResult, TaskStatus, VerificationCheck,
};
use crate::domain::name::SessionId;
use crate::domain::provider::Provider;
use crate::infra::{fs, hash};
use crate::test_support::hall_root;

fn seeded_hall() -> (tempfile::TempDir, Utf8PathBuf) {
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
    feature_create::create(
        &ctx,
        FeatureCreateInput {
            name: "child-feature".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    (guard, root)
}

fn approve_plan(ctx: &Ctx, feature: &FeatureName) {
    approve::approve(
        ctx,
        ApproveInput {
            feature: feature.to_string(),
            gate: "plan".to_owned(),
        },
    )
    .unwrap();
}

fn valid_report() -> CoordinatorReport {
    CoordinatorReport {
        summary: "done".to_owned(),
        tasks: vec![TaskResult {
            title: "t1".to_owned(),
            status: TaskStatus::Completed,
            result: "ok".to_owned(),
            context: Vec::new(),
            revision: None,
            open_questions: Vec::new(),
            agent_id: None,
        }],
        verification: vec![VerificationCheck {
            command: "cargo test".to_owned(),
            status: CheckStatus::Passed,
            summary: "passed".to_owned(),
        }],
        agents: Vec::new(),
        deviations: Vec::new(),
        blockers: Vec::new(),
        follow_ups: Vec::new(),
    }
}

#[test]
fn execute_finish_succeeds_without_live_session_view_dir() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root);
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();

    let plan_path = layout.plan_dir(&feature).join("plan.md");
    fs::write_text(&plan_path, "# Plan\nContent\n").unwrap();
    approve_plan(&ctx, &feature);
    let plan_fingerprint = hash::file(&plan_path).unwrap();

    let run_id = RunId::new("00000000-0000-4000-8000-000000000001").unwrap();
    let sess_id = SessionId::new("00000000-0000-4000-8000-000000000002").unwrap();
    let receipt = RunReceipt::start(
        run_id.clone(),
        feature.clone(),
        plan_path.clone(),
        plan_fingerprint,
        RunBaseline::empty(),
        sess_id,
        Provider::ClaudeCode,
        None,
        rfc3339_now(),
    );
    receipt.write(&layout).unwrap();

    let report_path = layout.feature_dir(&feature).join("report.json");
    fs::write_text(
        &report_path,
        &serde_json::to_string(&valid_report()).unwrap(),
    )
    .unwrap();

    // No live session view dir created under layout.sessions_dir() or feature.sessions_dir()
    let outcome = finish(
        &ctx,
        FinishInput {
            feature: feature.to_string(),
            plan: Some(plan_path.to_string()),
            report_json: report_path.to_string(),
            outcome: "succeeded".to_owned(),
        },
    )
    .expect("finish should fallback to receipt coordinator when no live session exists");

    assert_eq!(outcome.value.receipt.status, RunStatus::Succeeded);
    assert_eq!(outcome.value.receipt.outcome, Some(RunOutcome::Succeeded));
    assert!(RunReceipt::read(&layout, &feature).unwrap().is_none());

    let history = run::history(&layout, &feature).unwrap();
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, run_id);
    assert_eq!(history[0].status, RunStatus::Succeeded);
    assert_eq!(history[0].provenance, RunProvenance::Native);
}

#[test]
fn execute_finish_tolerates_checked_boxes_without_plan_diverged() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root);
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();

    let plan_path = layout.plan_dir(&feature).join("plan.md");
    let initial_plan = "# Plan\n\n### Wave 1\n- [ ] Task 1\n  - [ ] Subtask 1\n* [ ] Star task 2\n| [ ] | Table Task |\n";
    fs::write_text(&plan_path, initial_plan).unwrap();
    approve_plan(&ctx, &feature);
    let plan_fingerprint =
        crate::action::plan::identity::normalized_plan_fingerprint(&plan_path).unwrap();

    let run_id = RunId::new("00000000-0000-4000-8000-000000000001").unwrap();
    let sess_id = SessionId::new("00000000-0000-4000-8000-000000000002").unwrap();
    let receipt = RunReceipt::start(
        run_id.clone(),
        feature.clone(),
        plan_path.clone(),
        plan_fingerprint,
        RunBaseline::empty(),
        sess_id,
        Provider::ClaudeCode,
        None,
        rfc3339_now(),
    );
    receipt.write(&layout).unwrap();

    // Toggle checkboxes to checked variants (- [x], - [X], * [x], | [x] |)
    let executed_plan = "# Plan\n\n### Wave 1\n- [x] Task 1\n  - [X] Subtask 1\n* [x] Star task 2\n| [x] | Table Task |\n";
    fs::write_text(&plan_path, executed_plan).unwrap();

    let report_path = layout.feature_dir(&feature).join("report.json");
    fs::write_text(
        &report_path,
        &serde_json::to_string(&valid_report()).unwrap(),
    )
    .unwrap();

    let outcome = finish(
        &ctx,
        FinishInput {
            feature: feature.to_string(),
            plan: Some(plan_path.to_string()),
            report_json: report_path.to_string(),
            outcome: "succeeded".to_owned(),
        },
    )
    .expect("finish should succeed when only checkbox states changed");

    assert_eq!(outcome.value.receipt.status, RunStatus::Succeeded);
    assert_eq!(outcome.value.receipt.outcome, Some(RunOutcome::Succeeded));
}

#[test]
fn execute_finish_detects_semantic_plan_divergence() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root);
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();

    let plan_path = layout.plan_dir(&feature).join("plan.md");
    let initial_plan = "# Plan\n\n- [ ] Original Task Description\n";
    fs::write_text(&plan_path, initial_plan).unwrap();
    approve_plan(&ctx, &feature);
    let plan_fingerprint =
        crate::action::plan::identity::normalized_plan_fingerprint(&plan_path).unwrap();

    let run_id = RunId::new("00000000-0000-4000-8000-000000000001").unwrap();
    let sess_id = SessionId::new("00000000-0000-4000-8000-000000000002").unwrap();
    let receipt = RunReceipt::start(
        run_id.clone(),
        feature.clone(),
        plan_path.clone(),
        plan_fingerprint,
        RunBaseline::empty(),
        sess_id,
        Provider::ClaudeCode,
        None,
        rfc3339_now(),
    );
    receipt.write(&layout).unwrap();

    // Modify task description text
    let diverged_plan = "# Plan\n\n- [x] Modified Task Description\n";
    fs::write_text(&plan_path, diverged_plan).unwrap();

    let report_path = layout.feature_dir(&feature).join("report.json");
    fs::write_text(
        &report_path,
        &serde_json::to_string(&valid_report()).unwrap(),
    )
    .unwrap();

    let err = finish(
        &ctx,
        FinishInput {
            feature: feature.to_string(),
            plan: Some(plan_path.to_string()),
            report_json: report_path.to_string(),
            outcome: "succeeded".to_owned(),
        },
    )
    .expect_err("finish should fail when plan text changed");

    assert_eq!(err.code, "execute.plan_diverged");
    assert!(
        err.fix_actions[0]
            .command
            .as_deref()
            .is_some_and(|command| command.starts_with("ivar plan approve ")),
        "{err:?}"
    );
}

#[test]
fn report_schema_describes_the_report_and_lists_every_outcome() {
    let schema = serde_json::to_value(ReportSchema::current()).unwrap();

    assert_eq!(
        schema["outcomes"],
        serde_json::json!(["succeeded", "failed", "blocked"])
    );
    let report = &schema["report"];
    for field in [
        "summary",
        "tasks",
        "verification",
        "agents",
        "deviations",
        "blockers",
        "follow_ups",
    ] {
        assert!(
            report["properties"].get(field).is_some(),
            "schema is missing `{field}`: {report}"
        );
    }
    assert_eq!(
        report["required"],
        serde_json::json!(["summary", "tasks", "verification"])
    );
    assert_eq!(report["additionalProperties"], false);
}

/// #151: after `finish --outcome failed`, `status` with neither `--run` nor
/// `--history` shows that terminal receipt rather than "no matching run".
#[test]
fn status_without_flags_shows_a_run_finished_as_failed() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root);
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();

    let plan_path = layout.plan_dir(&feature).join("plan.md");
    fs::write_text(&plan_path, "# Plan\nContent\n").unwrap();
    approve_plan(&ctx, &feature);
    let run_id = RunId::new("00000000-0000-4000-8000-000000000001").unwrap();
    RunReceipt::start(
        run_id.clone(),
        feature.clone(),
        plan_path.clone(),
        hash::file(&plan_path).unwrap(),
        RunBaseline::empty(),
        SessionId::new("00000000-0000-4000-8000-000000000002").unwrap(),
        Provider::ClaudeCode,
        None,
        rfc3339_now(),
    )
    .write(&layout)
    .unwrap();
    let report_path = layout.feature_dir(&feature).join("report.json");
    fs::write_text(
        &report_path,
        &serde_json::to_string(&valid_report()).unwrap(),
    )
    .unwrap();
    finish(
        &ctx,
        FinishInput {
            feature: feature.to_string(),
            plan: Some(plan_path.to_string()),
            report_json: report_path.to_string(),
            outcome: "failed".to_owned(),
        },
    )
    .unwrap();

    let shown = crate::action::execute::status::status(
        &ctx,
        crate::action::execute::status::StatusInput {
            feature: feature.to_string(),
            plan: Some(plan_path.to_string()),
            history: false,
            run: None,
        },
    )
    .unwrap();

    assert_eq!(shown.value.receipts.len(), 1);
    assert_eq!(shown.value.receipts[0].id, run_id);
    assert_eq!(shown.value.receipts[0].status, RunStatus::Failed);
}

fn start_run(
    layout: &crate::store::layout::Layout,
    feature: &FeatureName,
    ctx: &Ctx,
) -> Utf8PathBuf {
    let plan_path = layout.plan_dir(feature).join("plan.md");
    fs::write_text(&plan_path, "# Plan\nContent\n").unwrap();
    approve_plan(ctx, feature);
    let receipt = RunReceipt::start(
        RunId::new("00000000-0000-4000-8000-000000000001").unwrap(),
        feature.clone(),
        plan_path.clone(),
        hash::file(&plan_path).unwrap(),
        RunBaseline::empty(),
        SessionId::new("00000000-0000-4000-8000-000000000002").unwrap(),
        Provider::ClaudeCode,
        None,
        rfc3339_now(),
    );
    receipt.write(layout).unwrap();
    plan_path
}

#[test]
fn contradicted_succeeded_is_refused_and_leaves_run_active_then_corrected_is_accepted() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root);
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();
    let plan_path = start_run(&layout, &feature, &ctx);
    let report_path = layout.feature_dir(&feature).join("report.json");
    let run = |report: &CoordinatorReport, outcome: &str| {
        fs::write_text(&report_path, &serde_json::to_string(report).unwrap()).unwrap();
        finish(
            &ctx,
            FinishInput {
                feature: feature.to_string(),
                plan: Some(plan_path.to_string()),
                report_json: report_path.to_string(),
                outcome: outcome.to_owned(),
            },
        )
    };

    let mut bad = valid_report();
    bad.verification.push(VerificationCheck {
        command: "cargo test".to_owned(),
        status: CheckStatus::Failed,
        summary: "boom".to_owned(),
    });
    let err = run(&bad, "succeeded").unwrap_err();
    assert_eq!(err.code, "execute.report_inconsistent");
    assert!(err.to_string().contains("failed_check"));
    assert!(!err.to_string().contains("boom"));
    assert!(RunReceipt::read(&layout, &feature).unwrap().is_some());
    assert_eq!(run::history(&layout, &feature).unwrap().len(), 1);
    assert_eq!(
        RunReceipt::read(&layout, &feature).unwrap().unwrap().status,
        RunStatus::Active
    );

    assert!(run(&bad, "failed").is_ok());
    assert!(RunReceipt::read(&layout, &feature).unwrap().is_none());
}

#[test]
fn consistency_lists_every_contradiction_of_succeeded() {
    use crate::domain::feature::{AgentRole, ReportInconsistency as R};
    let mut report = valid_report();
    assert!(report.consistency(RunOutcome::Succeeded).is_empty());
    report.tasks[0].status = TaskStatus::Skipped;
    report.verification[0].status = CheckStatus::Skipped;
    report.agents = vec![
        AgentRole {
            role: "a".into(),
            status: TaskStatus::Failed,
        },
        AgentRole {
            role: "b".into(),
            status: TaskStatus::Blocked,
        },
    ];
    report.blockers = vec!["x".into()];
    let codes: Vec<_> = report
        .consistency(RunOutcome::Succeeded)
        .into_iter()
        .map(R::code)
        .collect();
    assert_eq!(
        codes,
        [
            "no_completed_task",
            "no_passed_check",
            "failed_agent",
            "blocked_agent",
            "open_blocker"
        ]
    );
    assert!(report.consistency(RunOutcome::Failed).is_empty());
    assert!(report.consistency(RunOutcome::Blocked).is_empty());
}

#[test]
fn passed_and_failed_rows_of_the_same_command_are_refused() {
    let mut report = valid_report();
    report.verification.push(VerificationCheck {
        command: "cargo test".to_owned(),
        status: CheckStatus::Failed,
        summary: String::new(),
    });
    report.tasks.push(TaskResult {
        status: TaskStatus::Failed,
        ..report.tasks[0].clone()
    });
    report.tasks.push(TaskResult {
        status: TaskStatus::Blocked,
        ..report.tasks[0].clone()
    });
    let codes: Vec<_> = report
        .consistency(RunOutcome::Succeeded)
        .into_iter()
        .map(|i| i.code())
        .collect();
    assert_eq!(codes, ["failed_task", "blocked_task", "failed_check"]);
}
