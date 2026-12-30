//! Text checks over the shipped `ivar-plan-linear-issue` skill and the places
//! that send an agent to it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::shipped::shipped;

#[test]
fn the_skill_takes_an_issue_through_every_gate_and_never_skips_one_alone() {
    let skill = shipped("skills/ivar-plan-linear-issue/SKILL.md");
    assert!(skill.starts_with("---\nname: ivar-plan-linear-issue\n"));
    for needle in [
        "An issue is not an approved plan",
        "Load it before reading any code",
        "never authorizes `--no-plan`",
        "ivar feature create <name> --issue <ISSUE>",
        "ivar plan approve <feature> requirements",
        "ivar plan approve <feature> analysis",
        "ivar plan approve <feature> plan",
        "ivar plan refresh <feature> --check",
        "<!-- linear:ABC-123 -->",
        "`linear.changed`",
        "`linear.issue_in_use`",
        "`execute.plan_diverged`",
        "never pass it on your own",
        "with no issue identifier in its title or body",
    ] {
        assert!(skill.contains(needle), "the skill must say: {needle}");
    }
    let writing = shipped("skills/ivar-plan-linear-issue/references/linear.md");
    assert!(writing.contains("Never set a delegate"));
}

#[test]
fn whoever_plans_runs_or_delivers_is_sent_to_the_skill() {
    for file in [
        "skills/ivar-plan-feature/SKILL.md",
        "skills/ivar-execute-approved-plan/SKILL.md",
        "skills/ivar-deliver-feature/SKILL.md",
        "commands/feature-create.md",
    ] {
        assert!(
            shipped(file).contains("/ivar-plan-linear-issue"),
            "{file} must name the skill"
        );
    }
}

#[test]
fn every_hall_is_told_that_an_issue_is_not_a_plan() {
    let hall = ivar::domain::name::HallName::new("acme").unwrap();
    let block = ivar::harness::config::instructions::build_block(&hall, &[]);
    assert!(block.contains("A Linear issue is not an approved plan"));
    assert!(block.contains("load `/ivar-plan-linear-issue` before reading code"));
    let skill = ivar::harness::skills::catalog()
        .iter()
        .find(|skill| skill.id == "plan-linear-issue")
        .expect("the skill ships");
    assert_eq!(skill.files.len(), 2);
}
