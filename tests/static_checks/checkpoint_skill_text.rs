//! Text checks over the shipped `ivar-save-feature-progress` skill and the pointers to
//! it from `ivar-execute-approved-plan`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::shipped::shipped;

#[test]
fn checkpoint_skill_commits_pauses_pushes_and_says_how_to_continue() {
    let skill = shipped("skills/ivar-save-feature-progress/SKILL.md");
    assert!(
        skill.starts_with("---\nname: ivar-save-feature-progress\n"),
        "{skill}"
    );
    for needle in [
        "before switching machine",
        "git status --porcelain",
        "Conventional Commit",
        "Never use `--no-verify`",
        "Never commit secrets",
        "Never add AI attribution",
        "ivar feature execute status <feature> --json",
        "ivar feature execute pause <feature> --summary",
        "ivar feature push <feature>",
        "`feature.push_dirty`",
        "`feature.push_remote_moved`",
        "only when they say so",
        "ivar feature pull <feature>",
        "/ivar-execute-approved-plan",
    ] {
        assert!(
            skill.contains(needle),
            "ivar-save-feature-progress must say: {needle}"
        );
    }
    assert!(skill.len() < 20_000);
}

#[test]
fn checkpoint_skill_is_in_the_shipped_catalog() {
    let skill = ivar::harness::skills::catalog()
        .iter()
        .find(|skill| skill.id == "save-feature-progress")
        .expect("checkpoint is a shipped skill");
    assert_eq!(skill.skill_dir_name(), "ivar-save-feature-progress");
    assert_eq!(
        skill.skill_md(),
        shipped("skills/ivar-save-feature-progress/SKILL.md")
    );
}

#[test]
fn checkpoint_skill_is_where_execute_sends_a_stop() {
    let execute = shipped("skills/ivar-execute-approved-plan/SKILL.md");
    assert!(execute.contains("Each checkpoint already pushes the feature"));
    assert!(
        execute.contains(
            "**(c) Stop here**: checkpoint the wave, then load `/ivar-save-feature-progress`"
        ),
        "(c) Stop here must point to /ivar-save-feature-progress"
    );
    let recovery = execute
        .lines()
        .find(|line| line.starts_with("- **A usage limit or a dead coordinator:**"))
        .expect("the usage-limit recovery entry");
    assert!(
        recovery.contains("/ivar-save-feature-progress"),
        "{recovery}"
    );
    assert!(
        recovery.contains("ivar feature pull <feature>"),
        "{recovery}"
    );
}
