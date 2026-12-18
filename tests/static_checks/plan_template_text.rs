//! Text checks over the phase transitions and the `ivar-plan-feature` templates.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::shipped::shipped;

#[test]
fn packet_contract_links_a_requirement_to_an_observable_outcome() {
    let task = shipped("skills/ivar-plan-feature/references/task-template.md");
    let brief = shipped("skills/ivar-plan-feature/references/packet-brief.md");
    let plan = shipped("skills/ivar-plan-feature/references/plan-template.md");
    assert!(task.contains("**Requirement or decision:**"));
    assert!(task.contains("**Observable outcome:**"));
    assert!(brief.contains("Observable outcome"));
    assert!(plan.contains("## Review Focus"));
}

#[test]
fn discovery_handoff_preserves_the_source_of_decisions() {
    let explore = shipped("skills/ivar-investigate-problems-and-scope-changes/SKILL.md");
    let plan = shipped("skills/ivar-plan-feature/SKILL.md");
    assert!(explore.contains("Decisions delegated to the planner"));
    assert!(explore.contains("Decisions that change what gets built"));
    assert!(plan.contains("Changes since Discovery"));
    assert!(plan.contains("Observable verification seams"));
}

#[test]
fn phase_transitions_offer_approve_and_continue_and_templates_match_execute() {
    for path in [
        "skills/ivar-plan-feature/SKILL.md",
        "skills/ivar-execute-approved-plan/SKILL.md",
    ] {
        assert!(
            shipped(path).contains("Approve and continue"),
            "{path} needs a combined gate"
        );
    }
    let template = shipped("skills/ivar-plan-feature/references/plan-template.md");
    for stale in [
        "Deferred validation failures",
        "Human approval",
        "✅",
        "| Done |",
    ] {
        assert!(
            !template.contains(stale),
            "plan-template still tracks progress: {stale}"
        );
    }
    assert!(
        shipped("skills/ivar-plan-feature/references/task-template.md").contains("**Design ref:**")
    );
    assert!(shipped("skills/ivar-plan-feature/SKILL.md").contains("On omp"));
    assert!(shipped("skills/ivar-deliver-feature/SKILL.md").contains("## After delivery"));
}

#[test]
fn packet_context_section_is_planned_and_snapshotted_per_agent() {
    let task = shipped("skills/ivar-plan-feature/references/task-template.md");
    let sub = shipped("skills/ivar-execute-approved-plan/references/subagent.md");
    assert!(task.contains("**Context:**"));
    assert!(task.contains("<id> — <why>"));
    assert!(sub.contains("**Context:**"));
    assert!(sub.contains("ivar feature execute start"));
    assert!(!sub.contains("ivar context inspect --save"));
    assert!(sub.contains("ivar context bind <feature>/<task> <agent_id>"));
    let skill = shipped("skills/ivar-execute-approved-plan/SKILL.md");
    assert!(skill.contains("agent:<feature>/<task>"));
    assert!(skill.contains("ivar context bind <feature>/<task> <agent_id>"));
    assert!(!skill.contains("ivar context inspect --save"));
    assert!(!sub.contains("agent:<task>") && !skill.contains("agent:<task>"));
}
