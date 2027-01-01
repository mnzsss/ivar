use super::*;

// -- block ------------------------------------------------------------------

/// Blocked keeps the run id, the baseline and the lock, because the run is
/// not over — and its evidence lands on a checkpoint, not on `final_diff`.
#[test]
fn blocking_keeps_the_lock_and_puts_its_evidence_on_a_checkpoint() {
    let mut receipt = started();

    receipt
        .block(report(), diff(), session("01"), Provider::ClaudeCode, "T1")
        .unwrap();

    assert_eq!(receipt.status, RunStatus::Blocked);
    assert!(receipt.holds_lock());
    assert_eq!(receipt.terminated_at, None);
    assert_eq!(receipt.final_diff, None);
    assert_eq!(receipt.outcome, None);

    let checkpoint = receipt.checkpoints.last().unwrap();
    assert_eq!(checkpoint.kind, CheckpointKind::Blocked);
    assert_eq!(checkpoint.report.as_ref(), Some(&report()));
    assert_eq!(checkpoint.diff.as_ref(), Some(&diff()));
}

#[test]
fn blocking_an_already_blocked_run_is_refused() {
    let mut receipt = started();
    receipt
        .block(report(), diff(), session("01"), Provider::ClaudeCode, "T1")
        .unwrap();

    let refusal = receipt
        .block(report(), diff(), session("01"), Provider::ClaudeCode, "T2")
        .unwrap_err();

    assert_eq!(
        refusal,
        RunTransition::WrongState {
            status: RunStatus::Blocked,
            operation: "block",
        }
    );
}

// -- diverge ----------------------------------------------------------------

/// The coordinator's work is evidence whether or not its authorisation still
/// holds — so the report is kept, no outcome is accepted, and the pinned
/// fingerprint is *not* rewritten.
#[test]
fn diverging_preserves_the_submitted_report_without_re_authorising() {
    let mut receipt = started();

    receipt
        .diverge(
            "plan-fp-2",
            Some(report()),
            session("01"),
            Provider::ClaudeCode,
            "T1",
        )
        .unwrap();

    assert_eq!(receipt.status, RunStatus::Diverged);
    assert!(receipt.holds_lock());
    assert_eq!(receipt.plan_fingerprint, "plan-fp-1");
    assert_eq!(receipt.outcome, None);

    let checkpoint = receipt.checkpoints.last().unwrap();
    assert_eq!(checkpoint.kind, CheckpointKind::Diverged);
    assert_eq!(checkpoint.report.as_ref(), Some(&report()));
    assert_eq!(
        checkpoint.plan_fingerprint_from.as_deref(),
        Some("plan-fp-1")
    );
    assert_eq!(checkpoint.plan_fingerprint_to.as_deref(), Some("plan-fp-2"));
}

#[test]
fn a_blocked_run_that_diverges_still_needs_its_revision_accepted() {
    let mut receipt = started();
    receipt
        .block(report(), diff(), session("01"), Provider::ClaudeCode, "T1")
        .unwrap();
    receipt
        .diverge("plan-fp-2", None, session("01"), Provider::ClaudeCode, "T2")
        .unwrap();

    assert_eq!(receipt.status, RunStatus::Diverged);
    assert_eq!(receipt.plan_fingerprint, "plan-fp-1");
}

// -- accept revision --------------------------------------------------------

/// Lands on `Blocked`, never straight on `Active`: attaching a coordinator is
/// `start --resume`'s job, and collapsing the two would let a revision be
/// accepted by a session that then never picks the work up.
#[test]
fn accepting_a_revision_repins_the_plan_and_lands_on_blocked() {
    let mut receipt = started();
    receipt
        .diverge("plan-fp-2", None, session("01"), Provider::ClaudeCode, "T1")
        .unwrap();

    receipt
        .accept_revision("plan-fp-2", session("02"), Provider::ClaudeCode, "T2")
        .unwrap();

    assert_eq!(receipt.status, RunStatus::Blocked);
    assert_eq!(receipt.plan_fingerprint, "plan-fp-2");

    let checkpoint = receipt.checkpoints.last().unwrap();
    assert_eq!(checkpoint.kind, CheckpointKind::RevisionAccepted);
    assert_eq!(
        checkpoint.plan_fingerprint_from.as_deref(),
        Some("plan-fp-1")
    );
    assert_eq!(checkpoint.plan_fingerprint_to.as_deref(), Some("plan-fp-2"));
}

#[test]
fn an_accepted_revision_can_then_be_resumed() {
    let mut receipt = started();
    receipt
        .diverge("plan-fp-2", None, session("01"), Provider::ClaudeCode, "T1")
        .unwrap();
    receipt
        .accept_revision("plan-fp-2", session("01"), Provider::ClaudeCode, "T2")
        .unwrap();

    receipt
        .resume(session("03"), Provider::OpenCode, None, "T3")
        .unwrap();

    assert_eq!(receipt.status, RunStatus::Active);
}

/// "Nothing changed" means the caller is looking at a different file than
/// finish was — the receipt says the plan diverged.
#[test]
fn accepting_the_fingerprint_already_pinned_is_refused() {
    let mut receipt = started();
    receipt
        .diverge("plan-fp-2", None, session("01"), Provider::ClaudeCode, "T1")
        .unwrap();

    let refusal = receipt
        .accept_revision("plan-fp-1", session("01"), Provider::ClaudeCode, "T2")
        .unwrap_err();

    assert_eq!(
        refusal,
        RunTransition::RevisionUnchanged {
            fingerprint: "plan-fp-1".to_owned()
        }
    );
    assert_eq!(receipt.status, RunStatus::Diverged);
}

#[test]
fn accepting_a_revision_on_a_run_that_did_not_diverge_is_refused() {
    let mut receipt = started();

    assert_eq!(
        receipt
            .accept_revision("plan-fp-2", session("01"), Provider::ClaudeCode, "T1")
            .unwrap_err(),
        RunTransition::WrongState {
            status: RunStatus::Active,
            operation: "accept-revision",
        }
    );
}
