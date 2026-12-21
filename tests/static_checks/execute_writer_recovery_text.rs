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
        "- `succeeded` and the row's `run_id` is the current run's (`ivar feature execute status <feature> --json`):"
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
        "- `succeeded` and the row's `run_id` is another run's, because the run was restarted or replaced:",
        "recording it releases the reservation and nothing more. The packet is not done, since the",
        "`plan_fingerprint` (`ivar feature execute status <feature> --run <run_id> --json`) and the current",
        "run's. When they differ, or the old receipt cannot be read, treat the packet as not started:",
        "packet's own validation against the current packet; mark it done only when that passes, and",
        "otherwise correct or dispatch it again. Only a `succeeded` reservation of the current run",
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
