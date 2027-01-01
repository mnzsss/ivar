//! The run gate: the decision table, the draft exception, and the preview and
//! apply contract that share one blocker list.

use super::fixture::*;
use super::*;
use crate::domain::feature::{
    CheckStatus, CoordinatorReport, RepoDiff, RunBaseline, RunDiff, RunGate, RunId, RunOutcome,
    RunReceipt, RunStatus, TaskResult, TaskStatus, VerificationCheck,
};
use crate::domain::name::SessionId;
use crate::store::feature::run as run_store;

const RUN_ID: &str = "00000000-0000-4000-8000-0000000000a1";
const NEWER_RUN_ID: &str = "00000000-0000-4000-8000-0000000000a2";

fn report(task: TaskStatus, check: CheckStatus) -> CoordinatorReport {
    CoordinatorReport {
        summary: "done".to_owned(),
        tasks: vec![TaskResult {
            title: "t".to_owned(),
            status: task,
            result: "r".to_owned(),
            context: Vec::new(),
            revision: None,
            open_questions: Vec::new(),
            agent_id: None,
        }],
        verification: vec![VerificationCheck {
            command: "cargo test".to_owned(),
            status: check,
            summary: "s".to_owned(),
        }],
        agents: Vec::new(),
        deviations: Vec::new(),
        blockers: Vec::new(),
        follow_ups: Vec::new(),
    }
}

fn started(id: &str, plan_fp: &str, at: &str) -> RunReceipt {
    RunReceipt::start(
        RunId::new(id).unwrap(),
        FeatureName::new("checkout").unwrap(),
        "plan.md",
        plan_fp,
        RunBaseline::empty(),
        SessionId::new("00000000-0000-4000-8000-0000000000aa").unwrap(),
        Provider::ClaudeCode,
        None,
        at,
    )
}

fn diff_at(repo: &str, head: &str) -> RunDiff {
    let mut diff = RunDiff::default();
    diff.repos.insert(
        repo.to_owned(),
        RepoDiff {
            head: head.to_owned(),
            changes: Default::default(),
        },
    );
    diff
}

fn finished(
    id: &str,
    plan_fp: &str,
    outcome: RunOutcome,
    report: CoordinatorReport,
    diff: RunDiff,
) -> RunReceipt {
    let mut receipt = started(id, plan_fp, "2026-08-14T00:00:00Z");
    receipt
        .terminate(
            outcome,
            report,
            diff,
            SessionId::new("00000000-0000-4000-8000-0000000000aa").unwrap(),
            Provider::ClaudeCode,
            "2026-08-14T01:00:00Z",
        )
        .unwrap();
    receipt
}

/// Archive `receipt`, the way `finish` leaves a terminal run.
fn archive(root: &Utf8Path, receipt: &RunReceipt) {
    run_store::archive(&Layout::at(root), receipt).unwrap();
}

/// The previewed plan identity and the `api` branch tip.
fn facts(root: &Utf8Path) -> (String, String) {
    let preview = preview_json(root, preview_input("checkout"));
    (
        preview["preview"]["plan_identity"]
            .as_str()
            .unwrap()
            .to_owned(),
        preview["preview"]["repos"][0]["source_sha"]
            .as_str()
            .unwrap()
            .to_owned(),
    )
}

fn run_of(root: &Utf8Path, input: DeliverInput) -> serde_json::Value {
    preview_json(root, input)["preview"]["run"].clone()
}

fn blockers_of(root: &Utf8Path, input: DeliverInput) -> Vec<String> {
    preview_json(root, input)["blockers"]
        .as_array()
        .map(|all| {
            all.iter()
                .map(|blocker| blocker.as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default()
}

fn draft_input() -> DeliverInput {
    DeliverInput {
        global_metadata: PullRequestMetadata {
            title: Some("fix: diagnose".to_owned()),
            body: None,
            draft: Some(true),
        },
        ..preview_input("checkout")
    }
}

fn hall() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_with_promoted(&["api"]);
    approve_through_plan(&root);
    (guard, root)
}

#[test]
fn no_run_is_an_explicit_absence_and_creates_no_receipt() {
    let (_guard, root) = hall();

    let run = run_of(&root, preview_input("checkout"));

    assert_eq!(run["gate"], "absent");
    assert!(run["id"].is_null());
    assert!(blockers_of(&root, preview_input("checkout")).is_empty());
    let layout = Layout::at(&root);
    let feature = FeatureName::new("checkout").unwrap();
    assert!(RunReceipt::read(&layout, &feature).unwrap().is_none());
    assert!(run_store::history(&layout, &feature).unwrap().is_empty());
}

#[test]
fn an_active_blocked_or_diverged_run_blocks_preview_and_apply() {
    for status in [RunStatus::Active, RunStatus::Blocked, RunStatus::Diverged] {
        let (_guard, root) = hall();
        let mut receipt = started(RUN_ID, "fp", "2026-08-14T00:00:00Z");
        receipt.status = status;
        receipt.write(&Layout::at(&root)).unwrap();

        assert_eq!(run_of(&root, preview_input("checkout"))["gate"], "active");
        let blockers = blockers_of(&root, preview_input("checkout"));
        assert!(
            blockers.iter().any(|b| b.contains("run gate is active")),
            "{status}: {blockers:?}"
        );

        let fingerprint = preview_json(&root, preview_input("checkout"))["preview"]["fingerprint"]
            .as_str()
            .unwrap()
            .to_owned();
        let failure = deliver(
            &Ctx::new(root.clone()),
            apply_input("checkout", &fingerprint),
        )
        .unwrap_err();
        assert_eq!(failure.code, "deliver.blocked", "{status}");
        // The draft exception is for a terminal failure only.
        let failure = deliver(
            &Ctx::new(root.clone()),
            DeliverInput {
                preview: false,
                fingerprint: Some(
                    preview_json(&root, draft_input())["preview"]["fingerprint"]
                        .as_str()
                        .unwrap()
                        .to_owned(),
                ),
                ..draft_input()
            },
        )
        .unwrap_err();
        assert_eq!(failure.code, "deliver.blocked", "{status} with --draft");
    }
}

#[test]
fn a_failed_run_blocks_a_normal_push_even_once_archived() {
    let (_guard, root) = hall();
    let (plan, head) = facts(&root);
    archive(
        &root,
        &finished(
            RUN_ID,
            &plan,
            RunOutcome::Failed,
            report(TaskStatus::Failed, CheckStatus::Failed),
            diff_at("api", &head),
        ),
    );

    let run = run_of(&root, preview_input("checkout"));
    assert_eq!(run["gate"], "failed");
    assert_eq!(run["id"], RUN_ID);
    let blockers = blockers_of(&root, preview_input("checkout"));
    assert!(
        blockers.iter().any(|b| b.contains("run gate is failed")),
        "{blockers:?}"
    );
    let land = blockers_of(&root, land_preview_input("checkout"));
    assert!(
        land.iter().any(|b| b.contains("run gate is failed")),
        "land is never a draft: {land:?}"
    );
}

#[test]
fn a_succeeded_run_with_a_contradicting_report_is_failed() {
    let (_guard, root) = hall();
    let (plan, head) = facts(&root);
    archive(
        &root,
        &finished(
            RUN_ID,
            &plan,
            RunOutcome::Succeeded,
            report(TaskStatus::Failed, CheckStatus::Failed),
            diff_at("api", &head),
        ),
    );

    let run = run_of(&root, preview_input("checkout"));

    assert_eq!(run["gate"], "failed");
    assert!(run["reasons"][0].as_str().unwrap().contains("failed_task"));
}

#[test]
fn a_coherent_run_for_this_plan_and_head_delivers_normally() {
    let (_guard, root) = hall();
    let (plan, head) = facts(&root);
    archive(
        &root,
        &finished(
            RUN_ID,
            &plan,
            RunOutcome::Succeeded,
            report(TaskStatus::Completed, CheckStatus::Passed),
            diff_at("api", &head),
        ),
    );

    assert_eq!(run_of(&root, preview_input("checkout"))["gate"], "coherent");
    assert!(blockers_of(&root, preview_input("checkout")).is_empty());
    let applied = deliver_json(&root, preview_input("checkout"));
    assert_eq!(applied["preview"]["run"]["gate"], "coherent");
    assert!(
        applied["pushes"][0]["pushed"].as_bool().unwrap_or(true),
        "{applied}"
    );
}

#[test]
fn a_run_for_another_plan_head_or_participant_is_stale_and_warns() {
    let (_guard, root) = hall();
    let (plan, head) = facts(&root);
    let coherent = report(TaskStatus::Completed, CheckStatus::Passed);
    for (label, receipt) in [
        (
            "plan",
            finished(
                RUN_ID,
                "another-plan",
                RunOutcome::Succeeded,
                coherent.clone(),
                diff_at("api", &head),
            ),
        ),
        (
            "head",
            finished(
                RUN_ID,
                &plan,
                RunOutcome::Succeeded,
                coherent.clone(),
                diff_at("api", &"b".repeat(40)),
            ),
        ),
        (
            "participant",
            finished(
                RUN_ID,
                &plan,
                RunOutcome::Succeeded,
                coherent.clone(),
                diff_at("web", &head),
            ),
        ),
    ] {
        let layout = Layout::at(&root);
        let _ = std::fs::remove_dir_all(layout.run_archive_runs_dir(&receipt.feature));
        archive(&root, &receipt);

        let report = deliver(
            &Ctx::new(root.clone()),
            DeliverInput {
                preview: true,
                ..preview_input("checkout")
            },
        )
        .unwrap();
        let json = serde_json::to_value(&report).unwrap();
        assert_eq!(json["preview"]["run"]["gate"], "stale", "{label}");
        assert!(
            json["blockers"].as_array().is_none_or(Vec::is_empty),
            "{label}"
        );
        assert!(
            report
                .warnings
                .iter()
                .any(|w| w.code == "deliver.run_not_current"),
            "{label}: {:?}",
            report.warnings
        );
    }
}

#[test]
fn an_interrupted_run_has_no_current_proof_but_does_not_block() {
    let (_guard, root) = hall();
    let mut receipt = started(RUN_ID, "fp", "2026-08-14T00:00:00Z");
    receipt.interrupt("2026-08-14T01:00:00Z").unwrap();
    archive(&root, &receipt);

    let run = run_of(&root, preview_input("checkout"));

    assert_eq!(run["gate"], "stale");
    assert!(blockers_of(&root, preview_input("checkout")).is_empty());
}

#[test]
fn an_unreadable_future_or_foreign_receipt_is_refused_never_absent() {
    // A corrupt archive entry.
    let (_guard, root) = hall();
    let layout = Layout::at(&root);
    let feature = FeatureName::new("checkout").unwrap();
    let dir = layout.run_archive_runs_dir(&feature);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("{RUN_ID}.json")), "{not json").unwrap();
    assert_eq!(
        run_of(&root, preview_input("checkout"))["gate"],
        "unreadable"
    );
    assert!(
        blockers_of(&root, preview_input("checkout"))
            .iter()
            .any(|b| b.contains("run gate is unreadable"))
    );

    // A future schema version.
    let (_guard, root) = hall();
    let layout = Layout::at(&root);
    let mut value = serde_json::to_value(started(RUN_ID, "fp", "2026-08-14T00:00:00Z")).unwrap();
    value["version"] = serde_json::json!(99);
    std::fs::create_dir_all(layout.execution_dir(&feature)).unwrap();
    std::fs::write(layout.run_receipt(&feature), value.to_string()).unwrap();
    assert_eq!(
        run_of(&root, preview_input("checkout"))["gate"],
        "unreadable"
    );

    // A receipt that names another feature.
    let (_guard, root) = hall();
    let layout = Layout::at(&root);
    let mut foreign = started(RUN_ID, "fp", "2026-08-14T00:00:00Z");
    foreign.feature = FeatureName::new("elsewhere").unwrap();
    std::fs::create_dir_all(layout.run_archive_runs_dir(&feature)).unwrap();
    std::fs::write(
        layout.archived_run(&feature, &foreign.id),
        serde_json::to_string(&{
            let mut done = foreign.clone();
            done.interrupt("2026-08-14T01:00:00Z").unwrap();
            done
        })
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        run_of(&root, preview_input("checkout"))["gate"],
        "unreadable"
    );
}

#[test]
fn the_newest_run_decides() {
    let (_guard, root) = hall();
    let (plan, head) = facts(&root);
    archive(
        &root,
        &finished(
            RUN_ID,
            &plan,
            RunOutcome::Failed,
            report(TaskStatus::Failed, CheckStatus::Failed),
            diff_at("api", &head),
        ),
    );
    let mut newer = finished(
        NEWER_RUN_ID,
        &plan,
        RunOutcome::Succeeded,
        report(TaskStatus::Completed, CheckStatus::Passed),
        diff_at("api", &head),
    );
    newer.started_at = "2026-08-15T00:00:00Z".to_owned();
    archive(&root, &newer);

    let run = run_of(&root, preview_input("checkout"));

    assert_eq!(run["id"], NEWER_RUN_ID);
    assert_eq!(run["gate"], "coherent");
}

#[test]
fn a_new_run_or_a_changed_status_changes_the_fingerprint() {
    let (_guard, root) = hall();
    let (plan, head) = facts(&root);
    let fingerprint = |root: &Utf8Path| {
        preview_json(root, preview_input("checkout"))["preview"]["fingerprint"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let before = fingerprint(&root);
    archive(
        &root,
        &finished(
            RUN_ID,
            &plan,
            RunOutcome::Succeeded,
            report(TaskStatus::Completed, CheckStatus::Passed),
            diff_at("api", &head),
        ),
    );
    let with_run = fingerprint(&root);
    assert_ne!(before, with_run);

    let mut newer = finished(
        NEWER_RUN_ID,
        &plan,
        RunOutcome::Succeeded,
        report(TaskStatus::Completed, CheckStatus::Passed),
        diff_at("api", &head),
    );
    newer.started_at = "2026-08-15T00:00:00Z".to_owned();
    archive(&root, &newer);
    assert_ne!(with_run, fingerprint(&root));
}

#[test]
fn a_failed_run_allows_only_a_new_explicit_draft_pull_request() {
    let (_guard, root, fake) = on_github(&["api"]);
    let _gh = fake_gh_on_this_thread(&fake);
    let (plan, head) = facts(&root);
    archive(
        &root,
        &finished(
            RUN_ID,
            &plan,
            RunOutcome::Failed,
            report(TaskStatus::Failed, CheckStatus::Failed),
            diff_at("api", &head),
        ),
    );

    // Without --draft: refused.
    assert!(!blockers_of(&root, preview_input("checkout")).is_empty());
    // With --draft and no open PR: the diagnostic exception holds.
    assert!(blockers_of(&root, draft_input()).is_empty());
    let applied = apply_report(&root, draft_input());
    let json = serde_json::to_value(&applied).unwrap();
    assert_eq!(json["preview"]["run"]["gate"], "failed");
    assert!(
        fake.log().contains("--draft"),
        "a draft PR was created: {}",
        fake.log()
    );
}

#[test]
fn an_existing_open_pull_request_with_draft_is_refused_after_a_failed_run() {
    let (_guard, root, fake) = on_github(&["api"]);
    let _gh = fake_gh_on_this_thread(&fake);
    let (plan, head) = facts(&root);
    archive(
        &root,
        &finished(
            RUN_ID,
            &plan,
            RunOutcome::Failed,
            report(TaskStatus::Failed, CheckStatus::Failed),
            diff_at("api", &head),
        ),
    );
    fake.set_existing_pr(
        &Layout::at(&root).repo_bare(&RepoName::new("api").unwrap()),
        "checkout",
        "https://github.com/acme/api/pull/7",
        "main",
        "OPEN",
    );

    let blockers = blockers_of(&root, draft_input());

    assert!(
        blockers.iter().any(|b| b.contains("run gate is failed")),
        "{blockers:?}"
    );
}

#[test]
fn the_draft_exception_is_asked_again_before_the_push() {
    let (_guard, root, fake) = on_github(&["api"]);
    let _gh = fake_gh_on_this_thread(&fake);
    let layout = Layout::at(&root);
    let feature = FeatureName::new("checkout").unwrap();
    let preview = preview_json(&root, draft_input());
    let repo: DeliveryRepo =
        serde_json::from_value(preview["preview"]["repos"][0].clone()).unwrap();
    let failed = crate::domain::feature::DeliveryRun {
        id: Some(RUN_ID.to_owned()),
        gate: RunGate::Failed,
        reasons: Vec::new(),
    };

    super::super::run_gate::recheck_no_open_pull_request(
        &layout,
        &feature,
        &failed,
        std::slice::from_ref(&repo),
    )
    .unwrap();

    fake.set_existing_pr(
        &Layout::at(&root).repo_bare(&RepoName::new("api").unwrap()),
        "checkout",
        "https://github.com/acme/api/pull/7",
        "main",
        "OPEN",
    );
    let failure = super::super::run_gate::recheck_no_open_pull_request(
        &layout,
        &feature,
        &failed,
        std::slice::from_ref(&repo),
    )
    .unwrap_err();
    assert_eq!(failure.code, "deliver.run_open_pull_request");
}
