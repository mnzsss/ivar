use super::*;

// -- start ------------------------------------------------------------------

#[test]
fn a_started_run_is_active_native_and_pinned_to_its_plan() {
    let receipt = started();

    assert_eq!(receipt.version, RUN_CURRENT_VERSION);
    assert_eq!(receipt.status, RunStatus::Active);
    assert_eq!(receipt.provenance, RunProvenance::Native);
    assert_eq!(receipt.plan_fingerprint, "plan-fp-1");
    assert_eq!(receipt.plan_path, "plans/checkout/plan.md");
    assert_eq!(receipt.started_at, "2026-08-14T00:00:00Z");
    assert_eq!(receipt.updated_at, "2026-08-14T00:00:00Z");
    assert_eq!(receipt.terminated_at, None);
    assert_eq!(receipt.outcome, None);
    assert_eq!(receipt.final_diff, None);
    assert_eq!(receipt.legacy, None);
    assert!(receipt.holds_lock());
}

#[test]
fn starting_records_the_first_coordinator_and_a_started_checkpoint() {
    let receipt = started();

    assert_eq!(receipt.coordinators.len(), 1);
    assert_eq!(receipt.coordinators[0].session, session("01"));
    assert_eq!(receipt.coordinators[0].provider, Provider::ClaudeCode);
    assert_eq!(receipt.checkpoints.len(), 1);
    assert_eq!(receipt.checkpoints[0].kind, CheckpointKind::Started);
    assert_eq!(receipt.checkpoints[0].status, RunStatus::Active);
    assert_eq!(
        receipt.checkpoints[0].plan_fingerprint_to.as_deref(),
        Some("plan-fp-1")
    );
}

// -- resume -----------------------------------------------------------------

#[test]
fn resuming_a_blocked_run_makes_it_active_again() {
    let mut receipt = started();
    receipt
        .block(report(), diff(), session("01"), Provider::ClaudeCode, "T1")
        .unwrap();

    receipt
        .resume(session("02"), Provider::OpenCode, None, "T2")
        .unwrap();

    assert_eq!(receipt.status, RunStatus::Active);
    assert_eq!(receipt.updated_at, "T2");
    assert_eq!(
        receipt.checkpoints.last().unwrap().kind,
        CheckpointKind::Resumed
    );
}

/// A coordinator whose session died mid-run re-attaches without first having
/// to terminalize a run that was never finished.
#[test]
fn resuming_an_active_run_is_allowed() {
    let mut receipt = started();

    assert!(
        receipt
            .resume(session("02"), Provider::ClaudeCode, None, "T1")
            .is_ok()
    );
    assert_eq!(receipt.status, RunStatus::Active);
}

/// The plan moved. Adopting the new revision is `accept-revision`'s explicit
/// decision, never a side effect of re-attaching.
#[test]
fn resuming_a_diverged_run_is_refused() {
    let mut receipt = started();
    receipt
        .diverge("plan-fp-2", None, session("01"), Provider::ClaudeCode, "T1")
        .unwrap();

    let refusal = receipt
        .resume(session("02"), Provider::ClaudeCode, None, "T2")
        .unwrap_err();

    assert_eq!(
        refusal,
        RunTransition::WrongState {
            status: RunStatus::Diverged,
            operation: "resume",
        }
    );
    assert_eq!(receipt.status, RunStatus::Diverged);
}

/// The point of recording lineage rather than a provider conversation id: a
/// run may begin under Claude Code and continue under OpenCode, and the
/// honest claim is two ordered entries, not continuity of a vendor thread.
#[test]
fn cross_provider_lineage_preserves_order() {
    let mut receipt = started();
    receipt
        .resume(session("02"), Provider::OpenCode, None, "T1")
        .unwrap();
    receipt
        .resume(session("03"), Provider::ClaudeCode, None, "T2")
        .unwrap();

    let lineage: Vec<_> = receipt
        .coordinators
        .iter()
        .map(|entry| {
            (
                entry.session.to_string(),
                entry.provider,
                entry.attached_at.clone(),
            )
        })
        .collect();

    assert_eq!(
        lineage,
        vec![
            (
                session("01").to_string(),
                Provider::ClaudeCode,
                "2026-08-14T00:00:00Z".to_owned()
            ),
            (
                session("02").to_string(),
                Provider::OpenCode,
                "T1".to_owned()
            ),
            (
                session("03").to_string(),
                Provider::ClaudeCode,
                "T2".to_owned()
            ),
        ]
    );
    assert_eq!(
        receipt.current_coordinator().unwrap().session,
        session("03")
    );
}

/// A receipt should record that a coordinator re-attached. Collapsing repeats
/// would lose exactly that.
#[test]
fn re_attaching_the_same_session_still_appends_a_lineage_entry() {
    let mut receipt = started();

    receipt
        .resume(session("01"), Provider::ClaudeCode, None, "T1")
        .unwrap();

    assert_eq!(receipt.coordinators.len(), 2);
    assert_eq!(
        receipt.coordinators[0].session,
        receipt.coordinators[1].session
    );
}

// -- terminate --------------------------------------------------------------

#[test]
fn finishing_succeeded_terminalizes_with_its_final_evidence() {
    let mut receipt = started();

    receipt
        .terminate(
            RunOutcome::Succeeded,
            report(),
            diff(),
            session("01"),
            Provider::ClaudeCode,
            "T1",
        )
        .unwrap();

    assert_eq!(receipt.status, RunStatus::Succeeded);
    assert_eq!(receipt.outcome, Some(RunOutcome::Succeeded));
    assert_eq!(receipt.final_diff.as_ref(), Some(&diff()));
    assert_eq!(receipt.terminated_at.as_deref(), Some("T1"));
    assert!(!receipt.holds_lock());
    assert_eq!(
        receipt.checkpoints.last().unwrap().kind,
        CheckpointKind::Terminated
    );
}

#[test]
fn finishing_failed_terminalizes_too() {
    let mut receipt = started();

    receipt
        .terminate(
            RunOutcome::Failed,
            report(),
            diff(),
            session("01"),
            Provider::ClaudeCode,
            "T1",
        )
        .unwrap();

    assert_eq!(receipt.status, RunStatus::Failed);
    assert_eq!(receipt.outcome, Some(RunOutcome::Failed));
    assert!(!receipt.holds_lock());
}

/// A blocked outcome is recoverable, so routing it through the terminal path
/// is a caller bug — refused rather than quietly redirected to `block`.
#[test]
fn terminating_with_a_blocked_outcome_is_refused() {
    let mut receipt = started();

    let refusal = receipt
        .terminate(
            RunOutcome::Blocked,
            report(),
            diff(),
            session("01"),
            Provider::ClaudeCode,
            "T1",
        )
        .unwrap_err();

    assert_eq!(refusal, RunTransition::BlockedIsNotTerminal);
    assert_eq!(receipt.status, RunStatus::Active);
}

/// A blocked run must be resumed before it can be finished. Terminating
/// straight from `blocked` would let a coordinator that never re-attached
/// close a run someone else was answering.
#[test]
fn terminating_a_blocked_run_without_resuming_is_refused() {
    let mut receipt = started();
    receipt
        .block(report(), diff(), session("01"), Provider::ClaudeCode, "T1")
        .unwrap();

    assert_eq!(
        receipt
            .terminate(
                RunOutcome::Succeeded,
                report(),
                diff(),
                session("01"),
                Provider::ClaudeCode,
                "T2",
            )
            .unwrap_err(),
        RunTransition::WrongState {
            status: RunStatus::Blocked,
            operation: "finish",
        }
    );
}

/// The full recoverable round trip: block, re-attach under another provider,
/// then succeed.
#[test]
fn a_blocked_run_resumed_cross_provider_can_still_succeed() {
    let mut receipt = started();
    receipt
        .block(report(), diff(), session("01"), Provider::ClaudeCode, "T1")
        .unwrap();
    receipt
        .resume(session("02"), Provider::OpenCode, None, "T2")
        .unwrap();

    receipt
        .terminate(
            RunOutcome::Succeeded,
            report(),
            diff(),
            session("02"),
            Provider::OpenCode,
            "T3",
        )
        .unwrap();

    assert_eq!(receipt.status, RunStatus::Succeeded);
    assert_eq!(receipt.id, run_id());
    let kinds: Vec<_> = receipt.checkpoints.iter().map(|c| c.kind).collect();
    assert_eq!(
        kinds,
        vec![
            CheckpointKind::Started,
            CheckpointKind::Blocked,
            CheckpointKind::Resumed,
            CheckpointKind::Terminated,
        ]
    );
}

// -- terminal states refuse everything --------------------------------------

/// Nothing may change a run that is over — and the refusal says "already
/// over", not "wrong state", because those are two different fixes.
#[test]
fn every_transition_on_a_terminal_run_is_refused_as_already_terminal() {
    let mut base = started();
    base.terminate(
        RunOutcome::Succeeded,
        report(),
        diff(),
        session("01"),
        Provider::ClaudeCode,
        "T1",
    )
    .unwrap();

    let mut receipt = base.clone();
    assert_eq!(
        receipt
            .resume(session("02"), Provider::ClaudeCode, None, "T2")
            .unwrap_err(),
        RunTransition::AlreadyTerminal {
            status: RunStatus::Succeeded,
            operation: "resume",
        }
    );

    let mut receipt = base.clone();
    assert_eq!(
        receipt
            .block(report(), diff(), session("02"), Provider::ClaudeCode, "T2")
            .unwrap_err(),
        RunTransition::AlreadyTerminal {
            status: RunStatus::Succeeded,
            operation: "block",
        }
    );

    let mut receipt = base.clone();
    assert_eq!(
        receipt
            .diverge("plan-fp-2", None, session("02"), Provider::ClaudeCode, "T2")
            .unwrap_err(),
        RunTransition::AlreadyTerminal {
            status: RunStatus::Succeeded,
            operation: "diverge",
        }
    );

    let mut receipt = base.clone();
    assert_eq!(
        receipt
            .accept_revision("plan-fp-2", session("02"), Provider::ClaudeCode, "T2")
            .unwrap_err(),
        RunTransition::AlreadyTerminal {
            status: RunStatus::Succeeded,
            operation: "accept-revision",
        }
    );

    let mut receipt = base.clone();
    assert_eq!(
        receipt
            .terminate(
                RunOutcome::Failed,
                report(),
                diff(),
                session("02"),
                Provider::ClaudeCode,
                "T2",
            )
            .unwrap_err(),
        RunTransition::AlreadyTerminal {
            status: RunStatus::Succeeded,
            operation: "finish",
        }
    );

    let mut receipt = base;
    assert_eq!(
        receipt.interrupt("T2").unwrap_err(),
        RunTransition::AlreadyTerminal {
            status: RunStatus::Succeeded,
            operation: "restart",
        }
    );
}

// -- interrupt --------------------------------------------------------------

/// The run reported no outcome, and inventing one would be exactly the
/// dishonesty this state exists to avoid.
#[test]
fn interrupting_terminalizes_without_inventing_an_outcome() {
    let mut receipt = started();

    receipt.interrupt("T1").unwrap();

    assert_eq!(receipt.status, RunStatus::Interrupted);
    assert_eq!(receipt.outcome, None);
    assert_eq!(receipt.terminated_at.as_deref(), Some("T1"));
    assert!(!receipt.holds_lock());
    assert_eq!(
        receipt.checkpoints.last().unwrap().kind,
        CheckpointKind::Interrupted
    );
}

#[test]
fn interrupting_keeps_everything_collected_so_far() {
    let mut receipt = started();
    receipt
        .block(report(), diff(), session("01"), Provider::ClaudeCode, "T1")
        .unwrap();

    receipt.interrupt("T2").unwrap();

    assert_eq!(receipt.status, RunStatus::Interrupted);
    assert_eq!(receipt.checkpoints.len(), 3);
    assert_eq!(receipt.checkpoints[1].report.as_ref(), Some(&report()));
}

/// Every non-terminal state can be abandoned — that is what `--restart` is
/// for, and a diverged run is exactly the one a human is most likely to give
/// up on.
#[test]
fn any_non_terminal_run_can_be_interrupted() {
    let mut blocked = started();
    blocked
        .block(report(), diff(), session("01"), Provider::ClaudeCode, "T1")
        .unwrap();
    assert!(blocked.interrupt("T2").is_ok());

    let mut diverged = started();
    diverged
        .diverge("plan-fp-2", None, session("01"), Provider::ClaudeCode, "T1")
        .unwrap();
    assert!(diverged.interrupt("T2").is_ok());

    assert!(started().interrupt("T1").is_ok());
}

/// The last coordinator is carried onto the interrupted checkpoint, so the
/// receipt still says who was holding the run when it was abandoned.
#[test]
fn an_interrupted_checkpoint_names_the_coordinator_that_held_the_run() {
    let mut receipt = started();
    receipt
        .resume(session("02"), Provider::OpenCode, None, "T1")
        .unwrap();

    receipt.interrupt("T2").unwrap();

    let checkpoint = receipt.checkpoints.last().unwrap();
    assert_eq!(checkpoint.session.as_ref(), Some(&session("02")));
    assert_eq!(checkpoint.provider, Some(Provider::OpenCode));
}

// -- failures ---------------------------------------------------------------

/// Each refusal carries the one command that resolves it — a diverged run
/// points at accept-revision, a blocked one at resume.
#[test]
fn a_wrong_state_refusal_names_the_command_that_unsticks_it() {
    let diverged = Failure::from(RunTransition::WrongState {
        status: RunStatus::Diverged,
        operation: "resume",
    });
    assert_eq!(diverged.code, "execute.run_wrong_state");
    assert!(
        diverged.fix_actions[0].what.contains("accept-revision"),
        "a diverged run must be pointed at accept-revision"
    );

    let blocked = Failure::from(RunTransition::WrongState {
        status: RunStatus::Blocked,
        operation: "finish",
    });
    assert!(blocked.fix_actions[0].what.contains("--resume"));
}

#[test]
fn a_terminal_refusal_points_at_starting_a_new_run() {
    let failure = Failure::from(RunTransition::AlreadyTerminal {
        status: RunStatus::Succeeded,
        operation: "resume",
    });

    assert_eq!(failure.code, "execute.run_terminal");
    assert!(failure.fix_actions[0].what.contains("start"));
}

#[test]
fn an_unknown_outcome_lists_the_ones_that_exist() {
    let failure = Failure::from(UnknownRunOutcome("done".to_owned()));

    assert_eq!(failure.code, "execute.unknown_outcome");
    assert!(failure.what.contains("succeeded"));
}
