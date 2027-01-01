#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::action::execute::checkpoint::{CheckpointInput, checkpoint};
use crate::action::execute::finish::{FinishInput, finish};
use crate::action::execute::pause::{PauseInput, pause};
use crate::action::execute::start as execute_start;
use crate::action::feature::create::{self as feature_create, CreateInput as FeatureCreateInput};
use crate::action::hall::{self, InitInput};
use crate::action::plan::approve::{self, ApproveInput};
use crate::domain::feature::RunStatus;
use crate::domain::name::SessionId;
use crate::domain::provider::{Provider, T3ThreadId};
use crate::domain::session::SessionState;
use crate::error::{Failure, Report};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::test_support::hall_root;

fn seeded_execution_hall() -> (tempfile::TempDir, Utf8PathBuf) {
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

fn approve_plan(ctx: &Ctx) {
    approve::approve(
        ctx,
        ApproveInput {
            feature: "child-feature".to_owned(),
            gate: "plan".to_owned(),
        },
    )
    .unwrap();
}

fn write_feature_session(layout: &Layout, feature: &FeatureName) {
    let sess_id = SessionId::new("00000000-0000-4000-8000-000000000002").unwrap();
    let view_dir = layout.feature_session(feature, &sess_id);
    fs::ensure_dir(&view_dir).unwrap();
    let mut state = SessionState::new(Provider::ClaudeCode, "2026-01-01T00:00:00Z");
    state.bind(feature.clone(), "2026-01-01T00:00:00Z");
    state.write(&view_dir).unwrap();
}

fn write_report(layout: &Layout, feature: &FeatureName) -> Utf8PathBuf {
    let report_path = layout.feature_dir(feature).join("report.json");
    let report = crate::domain::feature::CoordinatorReport {
        summary: "done".to_owned(),
        tasks: vec![crate::domain::feature::TaskResult {
            title: "t1".to_owned(),
            status: crate::domain::feature::TaskStatus::Completed,
            result: "ok".to_owned(),
            context: Vec::new(),
            revision: None,
            open_questions: Vec::new(),
            agent_id: None,
        }],
        verification: vec![crate::domain::feature::VerificationCheck {
            command: "cargo test".to_owned(),
            status: crate::domain::feature::CheckStatus::Passed,
            summary: "passed".to_owned(),
        }],
        agents: Vec::new(),
        deviations: Vec::new(),
        blockers: Vec::new(),
        follow_ups: Vec::new(),
    };
    fs::write_text(&report_path, &serde_json::to_string(&report).unwrap()).unwrap();
    report_path
}

#[test]
fn execute_start_pins_normalized_plan_fingerprint() {
    let (_guard, root) = seeded_execution_hall();
    let ctx = Ctx::new(root.clone());
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();
    let plan = layout.plan_dir(&feature).join("plan.md");
    fs::write_text(&plan, "# Plan\n\n- [ ] Execute task\n").unwrap();
    approve_plan(&ctx);
    write_feature_session(&layout, &feature);

    execute_start::start(
        &ctx,
        execute_start::StartInput {
            feature: feature.to_string(),
            plan: Some(plan.to_string()),
            resume: false,
            restart: false,
            mode: None,
            session: None,
        },
    )
    .unwrap();
    fs::write_text(&plan, "# Plan\n\n- [x] Execute task\n").unwrap();

    let report = write_report(&layout, &feature);
    let outcome = finish(
        &ctx,
        FinishInput {
            feature: feature.to_string(),
            plan: Some(plan.to_string()),
            report_json: report.to_string(),
            outcome: "succeeded".to_owned(),
        },
    )
    .expect("checkbox progress must not diverge a receipt created by execute start");

    assert_eq!(outcome.value.receipt.status, RunStatus::Succeeded);
}

#[test]
fn execute_restart_accepts_an_approved_plan_with_recorded_progress() {
    let (_guard, root) = seeded_execution_hall();
    let ctx = Ctx::new(root.clone());
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();
    let plan = layout.plan_dir(&feature).join("plan.md");
    fs::write_text(
        &plan,
        "# Plan\n\n### Wave 1 — ship it\n\n- [ ] Execute task\n",
    )
    .unwrap();
    approve_plan(&ctx);
    write_feature_session(&layout, &feature);
    let start_input = |restart| execute_start::StartInput {
        feature: feature.to_string(),
        plan: Some(plan.to_string()),
        resume: false,
        restart,
        mode: None,
        session: None,
    };

    fs::write_text(
        &plan,
        "# Plan\n\n### Wave 1 — ship it ✅\n\n- [x] Execute task\n",
    )
    .unwrap();

    execute_start::start(&ctx, start_input(true))
        .expect("recorded wave progress must not revoke the plan approval");
}

#[test]
fn execute_start_without_plan_uses_the_feature_plan() {
    let (_guard, root) = seeded_execution_hall();
    let ctx = Ctx::new(root.clone());
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();
    let plan = layout.plan_dir(&feature).join("plan.md");
    fs::write_text(&plan, "# Plan\n\n- [ ] Execute task\n").unwrap();
    approve_plan(&ctx);
    write_feature_session(&layout, &feature);

    let outcome = execute_start::start(
        &ctx,
        execute_start::StartInput {
            feature: feature.to_string(),
            plan: None,
            resume: false,
            restart: false,
            mode: None,
            session: None,
        },
    )
    .expect("an omitted --plan must resolve to the feature's plan.md");

    assert_eq!(outcome.value.receipt.plan_path, plan);
}
#[test]
fn execute_start_records_specified_mode() {
    let (_guard, root) = seeded_execution_hall();
    let ctx = Ctx::new(root.clone());
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();
    let plan = layout.plan_dir(&feature).join("plan.md");
    fs::write_text(&plan, "# Plan\n\n- [ ] Execute task\n").unwrap();
    approve_plan(&ctx);
    write_feature_session(&layout, &feature);

    let outcome = execute_start::start(
        &ctx,
        execute_start::StartInput {
            feature: feature.to_string(),
            plan: None,
            resume: false,
            restart: false,
            mode: Some("goal".to_owned()),
            session: None,
        },
    )
    .unwrap();

    assert_eq!(
        outcome.value.receipt.mode,
        crate::domain::feature::RunMode::Goal
    );

    let mut human = Vec::new();
    outcome.value.write_human(&mut human).unwrap();
    let human = String::from_utf8(human).unwrap();
    assert!(human.contains("(mode goal)"));
}

#[test]
fn execute_start_omitted_mode_defaults_to_default_mode() {
    let (_guard, root) = seeded_execution_hall();
    let ctx = Ctx::new(root.clone());
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();
    let plan = layout.plan_dir(&feature).join("plan.md");
    fs::write_text(&plan, "# Plan\n\n- [ ] Execute task\n").unwrap();
    approve_plan(&ctx);
    write_feature_session(&layout, &feature);

    let outcome = execute_start::start(
        &ctx,
        execute_start::StartInput {
            feature: feature.to_string(),
            plan: None,
            resume: false,
            restart: false,
            mode: None,
            session: None,
        },
    )
    .unwrap();

    assert_eq!(
        outcome.value.receipt.mode,
        crate::domain::feature::RunMode::Default
    );
}

#[test]
fn execute_resume_without_mode_preserves_existing_mode() {
    let (_guard, root) = seeded_execution_hall();
    let ctx = Ctx::new(root.clone());
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();
    let plan = layout.plan_dir(&feature).join("plan.md");
    fs::write_text(&plan, "# Plan\n\n- [ ] Execute task\n").unwrap();
    approve_plan(&ctx);
    write_feature_session(&layout, &feature);

    execute_start::start(
        &ctx,
        execute_start::StartInput {
            feature: feature.to_string(),
            plan: None,
            resume: false,
            restart: false,
            mode: Some("goal".to_owned()),
            session: None,
        },
    )
    .unwrap();

    let resumed = execute_start::start(
        &ctx,
        execute_start::StartInput {
            feature: feature.to_string(),
            plan: None,
            resume: true,
            restart: false,
            mode: None,
            session: None,
        },
    )
    .unwrap();

    assert_eq!(
        resumed.value.receipt.mode,
        crate::domain::feature::RunMode::Goal
    );
}

#[test]
fn execute_resume_with_mode_switches_mode_and_appends_checkpoint() {
    let (_guard, root) = seeded_execution_hall();
    let ctx = Ctx::new(root.clone());
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();
    let plan = layout.plan_dir(&feature).join("plan.md");
    fs::write_text(&plan, "# Plan\n\n- [ ] Execute task\n").unwrap();
    approve_plan(&ctx);
    write_feature_session(&layout, &feature);

    execute_start::start(
        &ctx,
        execute_start::StartInput {
            feature: feature.to_string(),
            plan: None,
            resume: false,
            restart: false,
            mode: Some("goal".to_owned()),
            session: None,
        },
    )
    .unwrap();

    let resumed = execute_start::start(
        &ctx,
        execute_start::StartInput {
            feature: feature.to_string(),
            plan: None,
            resume: true,
            restart: false,
            mode: Some("default".to_owned()),
            session: None,
        },
    )
    .unwrap();

    assert_eq!(
        resumed.value.receipt.mode,
        crate::domain::feature::RunMode::Default
    );
    let last_cp = resumed.value.receipt.checkpoints.last().unwrap();
    assert_eq!(
        last_cp.kind,
        crate::domain::feature::CheckpointKind::ModeChanged
    );
    assert_eq!(
        last_cp.mode_from,
        Some(crate::domain::feature::RunMode::Goal)
    );
    assert_eq!(
        last_cp.mode_to,
        Some(crate::domain::feature::RunMode::Default)
    );
}

#[test]
fn execute_start_rejects_invalid_mode() {
    let (_guard, root) = seeded_execution_hall();
    let ctx = Ctx::new(root.clone());
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();
    let plan = layout.plan_dir(&feature).join("plan.md");
    fs::write_text(&plan, "# Plan\n\n- [ ] Execute task\n").unwrap();
    approve_plan(&ctx);
    write_feature_session(&layout, &feature);

    let err = execute_start::start(
        &ctx,
        execute_start::StartInput {
            feature: feature.to_string(),
            plan: None,
            resume: false,
            restart: false,
            mode: Some("turbo".to_owned()),
            session: None,
        },
    )
    .unwrap_err();

    assert_eq!(err.code, "execute.unknown_mode");
}

const AMBIENT: &str = "00000000-0000-4000-8000-000000000003";

fn write_feature_session_with_id(layout: &Layout, feature: &FeatureName, id: &str) {
    let view_dir = layout.feature_session(feature, &SessionId::new(id).unwrap());
    fs::ensure_dir(&view_dir).unwrap();
    let mut state = SessionState::new(Provider::OpenCode, "2026-01-02T00:00:00Z");
    state.bind(feature.clone(), "2026-01-02T00:00:00Z");
    state.write(&view_dir).unwrap();
}

fn hall_with_two_live_sessions() -> (tempfile::TempDir, Ctx, Layout, FeatureName, Utf8PathBuf) {
    let (guard, root) = seeded_execution_hall();
    let ctx = Ctx::new(root);
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();
    let plan = layout.plan_dir(&feature).join("plan.md");
    fs::write_text(&plan, "# Plan\n\n- [ ] Execute task\n").unwrap();
    approve_plan(&ctx);
    write_feature_session(&layout, &feature);
    write_feature_session_with_id(&layout, &feature, AMBIENT);
    (guard, ctx, layout, feature, plan)
}

fn start_from(
    feature: &FeatureName,
    plan: &Utf8Path,
    session: Option<&str>,
) -> execute_start::StartInput {
    execute_start::StartInput {
        feature: feature.to_string(),
        plan: Some(plan.to_string()),
        resume: false,
        restart: false,
        mode: None,
        session: session.map(str::to_owned),
    }
}

#[test]
fn execute_start_binds_the_ambient_session_when_the_feature_has_two() {
    let (_guard, ctx, layout, feature, plan) = hall_with_two_live_sessions();

    let receipt = execute_start::start(&ctx, start_from(&feature, &plan, Some(AMBIENT)))
        .unwrap()
        .value
        .receipt;

    assert_eq!(receipt.coordinators[0].session.as_str(), AMBIENT);
    let (coordinator, provider) =
        crate::action::execute::resolve_coordinator(&layout, &feature, &receipt).unwrap();
    assert_eq!(coordinator.as_str(), AMBIENT);
    assert_eq!(provider, Provider::OpenCode);
}

#[test]
fn execute_start_without_a_matching_ambient_session_stays_ambiguous() {
    let (_guard, ctx, _layout, feature, plan) = hall_with_two_live_sessions();

    for ambient in [None, Some("00000000-0000-4000-8000-000000000099")] {
        let failure = execute_start::start(&ctx, start_from(&feature, &plan, ambient)).unwrap_err();
        assert_eq!(failure.code, "session.ambiguous");
    }
}

fn ctx_in_thread(root: &Utf8Path, thread: &str) -> Ctx {
    Ctx::new(root.to_owned()).with_t3_thread(Some(T3ThreadId::new(thread).unwrap()))
}

fn run_command(ctx: &Ctx, resume: bool, restart: bool) -> Outcome<StartOutcome> {
    execute_start::start(
        ctx,
        execute_start::StartInput {
            feature: "child-feature".to_owned(),
            plan: None,
            resume,
            restart,
            mode: None,
            session: None,
        },
    )
}

fn wave_one(ctx: &Ctx) -> Result<(), Failure> {
    checkpoint(
        ctx,
        CheckpointInput {
            feature: "child-feature".to_owned(),
            wave: 1,
            summary: "wave 1 approved".to_owned(),
        },
    )
    .map(|_| ())
}

fn pause_run(ctx: &Ctx) {
    pause(
        ctx,
        PauseInput {
            feature: "child-feature".to_owned(),
            summary: "stopped at wave 1".to_owned(),
        },
    )
    .unwrap();
}

/// A hall with an approved plan and a feature session, ready to start a run.
fn threaded_hall() -> (tempfile::TempDir, Utf8PathBuf, Utf8PathBuf) {
    let (guard, root) = seeded_execution_hall();
    let ctx = Ctx::new(root.clone());
    let layout = discover_hall(&ctx).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();
    let plan = layout.plan_dir(&feature).join("plan.md");
    fs::write_text(&plan, "# Plan\n\n### Wave 1\n").unwrap();
    approve_plan(&ctx);
    write_feature_session(&layout, &feature);
    (guard, root, plan)
}

fn last_thread(outcome: &Report<StartOutcome>) -> Option<String> {
    let coordinator = outcome.value.receipt.coordinators.last().unwrap();
    coordinator.t3_thread.as_ref().map(ToString::to_string)
}

#[test]
fn execute_start_records_the_calling_thread_on_start_restart_and_resume() {
    let (_guard, root, _plan) = threaded_hall();

    let started = run_command(&ctx_in_thread(&root, "a"), false, false).unwrap();
    assert_eq!(last_thread(&started).as_deref(), Some("a"));
    let restarted = run_command(&ctx_in_thread(&root, "b"), false, true).unwrap();
    assert_eq!(last_thread(&restarted).as_deref(), Some("b"));
    let resumed = run_command(&ctx_in_thread(&root, "b"), true, false).unwrap();
    assert_eq!(last_thread(&resumed).as_deref(), Some("b"));
    let unthreaded = run_command(&Ctx::new(root), true, false).unwrap();
    assert_eq!(last_thread(&unthreaded), None);
}

#[test]
fn another_thread_is_refused_and_the_receipt_is_not_rewritten() {
    let (_guard, root, plan) = threaded_hall();
    run_command(&ctx_in_thread(&root, "thread-a"), false, false).unwrap();
    // A changed plan would write `diverged` if the thread were checked late.
    fs::write_text(&plan, "# Plan\n\n### Wave 1\nchanged\n").unwrap();
    let layout = discover_hall(&Ctx::new(root.clone())).unwrap();
    let feature = FeatureName::new("child-feature").unwrap();
    let path = layout.run_receipt(&feature);
    let before = fs::read_text(&path).unwrap();
    let other = ctx_in_thread(&root, "thread-b");
    let report = write_report(&layout, &feature);

    let refusals = [
        run_command(&other, true, false).map(|_| ()).unwrap_err(),
        wave_one(&other).unwrap_err(),
        finish(
            &other,
            FinishInput {
                feature: feature.to_string(),
                plan: None,
                report_json: report.to_string(),
                outcome: "succeeded".to_owned(),
            },
        )
        .map(|_| ())
        .unwrap_err(),
    ];

    for failure in refusals {
        assert_eq!(failure.code, "execute.run_coordinated_elsewhere");
        assert!(failure.expected.as_deref().unwrap().contains("thread-a"));
        assert!(failure.actual.as_deref().unwrap().contains("thread-b"));
        assert_eq!(failure.fix_actions[0].command, None);
    }
    assert_eq!(fs::read_text(&path).unwrap(), before);
}

#[test]
fn a_paused_run_moves_to_the_thread_that_resumes_it() {
    let (_guard, root, _plan) = threaded_hall();
    let first = ctx_in_thread(&root, "a");
    let second = ctx_in_thread(&root, "b");
    run_command(&first, false, false).unwrap();
    wave_one(&first).expect("the recorded thread is not refused");
    wave_one(&Ctx::new(root)).expect("a caller with no thread is not refused");

    // `pause` does not check the thread: it is how a run changes hands.
    pause_run(&second);
    run_command(&second, true, false).expect("a blocked run resumes from any thread");

    assert_eq!(
        wave_one(&first).unwrap_err().code,
        "execute.run_coordinated_elsewhere"
    );
    wave_one(&second).unwrap();
}
