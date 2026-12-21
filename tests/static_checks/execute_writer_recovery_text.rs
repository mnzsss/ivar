//! Text checks over how the shipped `ivar-execute-approved-plan` skill recovers
//! writer reservations a dead or replaced coordinator left behind.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::execute_skill_text::{ROUTING, routing_text};
use crate::shipped::shipped;

/// A resuming coordinator reconciles open writers before it resolves the
/// policy, then branches on the reconciled outcome.
#[test]
fn routing_reconciles_writers_before_resolving_and_branches_on_the_outcome() {
    let execute = shipped("skills/ivar-execute-approved-plan/SKILL.md");
    let routing = routing_text();
    assert!(execute.contains("`ivar workflow writers <feature> --json`"));
    assert!(execute.contains("before you resolve anything"));
    assert!(execute.contains("even when the `implementation` policy has since been removed"));
    assert!(execute.contains("`ivar workflow resolve --feature <feature> --json`"));
    assert!(routing.contains("`ivar workflow writers <feature> --json`"));
    assert!(routing.contains("whether or not `implementation` is still configured"));
    assert!(routing.contains(
        "- `succeeded`, the row's `run_id` is the current run's **and** the row's `plan_fingerprint` equals"
    ));
    assert!(routing.contains("do not `select` again"));
    assert!(routing.contains("- `task_failed`: inspect the partial work"));
    assert!(
        routing.contains(
            "`01-implement.md`, `tasks/01-implement.md` and `01-implement` are one packet"
        )
    );
}

/// Recovery records every outcome, resolves the current policy and only then
/// acts; a writer of a superseded run never completes the current packet.
#[test]
fn recovery_resolves_before_selecting_and_never_trusts_a_superseded_writer() {
    let execute = shipped("skills/ivar-execute-approved-plan/SKILL.md");
    let routing = routing_text();
    for phrase in [
        "Reconcile in two passes. Pass 1 only records: it never calls `select`, `resolve` or `delegate_task`.",
        "A recorded provider failure is only collected here: do not `select` the next candidate yet.",
        "**Pass 2, resolve, then act.** With every row recorded, run",
        "`model_unavailable`): inspect the worktree, keep what matches the packet, then `select` the",
        "next candidate from the policy you just resolved.",
        "- `succeeded` in any other case: recording it releases the reservation and nothing more. The",
        "packet is not done, since the current plan may ask for different work under the same file name.",
        "changed the plan and kept the run id (another `plan_fingerprint`); the row carries the",
        "When that fingerprint is empty or differs from the current one, treat the packet as not started:",
        "one (only the run changed), run the packet's own validation against the current packet and mark",
        "`workflow.writer_run_not_active`",
        "It is refused with `workflow.writer_plan_changed` when the request's `plan_fingerprint` (the one",
        "`ivar feature rename` of the feature has not finished: run it again with the same arguments.",
        "`writer_busy` until pass 1 above reconciles it.",
        "A `select` with a `writer` is refused with `workflow.writer_run_superseded` when its `run_id` is not",
    ] {
        assert!(routing.contains(phrase), "routing lacks: {phrase}");
    }
    assert!(
        execute.contains("as `references/writer-recovery.md` says, before you resolve anything")
    );
    assert!(shipped(ROUTING).contains("read [writer-recovery.md](writer-recovery.md) and follow"));
    assert!(execute.contains("Reconcile in two passes: record every open writer's outcome first"));
    assert!(
        execute.contains("and only then `select` or dispatch what the recorded outcomes call for.")
    );
    assert!(
        execute.contains("does not complete a packet: verify the work against the current plan")
    );
}

/// Reconciliation covers every run start and a run that came from another
/// machine, and the review barrier keeps the run's override.
#[test]
fn execute_reconciles_every_run_start_and_keeps_the_override_in_review() {
    let execute = shipped("skills/ivar-execute-approved-plan/SKILL.md");
    let routing = routing_text();
    assert!(
        execute.contains("At every run start (a new run, a resumed run and a `--restart`ed run)")
    );
    assert!(execute.contains("`--restart` abandons the receipt, not the child process"));
    assert!(execute.contains("ask the human to confirm the previous machine's writers have stopped before dispatching anything"));
    assert!(execute.contains("never resolve without `--feature` inside a run"));
    assert!(execute.contains("reuse it for both axes"));
    assert!(routing.contains("`--restart` interrupts the receipt, not the child process, so a restarted run reconciles too."));
    assert!(
        routing.contains(
            "**Another machine.** The routing state and `workflow-writers.json` are local"
        )
    );
    assert!(
        routing.contains("The Run Receipt records each coordinator's session and provider but not")
    );
    assert!(routing.contains("with no confirmation, dispatch nothing."));
}

/// Recovered work counts only under the plan it was reserved under: the row's
/// fingerprint, not the run id alone, decides, and the superseded-run refusal
/// is not mistaken for a release of what that run left.
#[test]
fn recovery_checks_the_reserved_plan_fingerprint_and_keeps_a_superseded_reservation() {
    let routing = routing_text();
    assert!(routing.contains("`execute accept-revision`"));
    assert!(routing.contains("the row's `plan_fingerprint` equals"));
    let reference = shipped(ROUTING);
    assert!(reference.contains("`{feature, task, run_id, plan_fingerprint}`"));
    assert!(reference.contains("`ivar feature execute status <feature> --json`"));
    assert!(reference.contains("`workflow.writer_plan_changed`"));
    assert!(reference.contains("`workflow.writer_rename_pending`"));
    assert!(routing.contains("an empty one means the reservation predates the field"));
    assert!(
        routing
            .contains("*new* request from a superseded run, but a reservation that run left stays")
    );
    assert!(!routing.contains("`--run <run_id> --json`"));
}
