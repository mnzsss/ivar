//! Checks over the shipped `ivar-configure-models` skill.

#![allow(clippy::expect_used, clippy::panic)]

use ivar::domain::workflow::WorkflowPolicy;

use crate::shipped::shipped;

const SKILL: &str = "skills/ivar-configure-models/SKILL.md";

#[test]
fn configure_models_skill_is_in_the_shipped_catalog() {
    let skill = ivar::harness::skills::catalog()
        .iter()
        .find(|skill| skill.id == "configure-models")
        .expect("configure-models is a shipped skill");
    assert_eq!(skill.skill_md(), shipped(SKILL));
    assert!(
        skill
            .skill_md()
            .starts_with("---\nname: ivar-configure-models\n")
    );
}

#[test]
fn configure_models_skill_example_is_a_valid_policy() {
    let skill = shipped(SKILL);
    let (_, rest) = skill.split_once("```json\n").expect("a JSON example");
    let (example, _) = rest.split_once("```").expect("a closed JSON example");
    let example: serde_json::Value = serde_json::from_str(example).expect("valid JSON");
    let workflow = example.get("workflow").expect("a `workflow` key");
    let policy: WorkflowPolicy =
        serde_json::from_value(workflow.clone()).expect("the `workflow` shape");
    policy.validate().expect("a policy ivar accepts");
}

#[test]
fn configure_models_skill_asks_before_writing_and_respects_the_guard() {
    let skill = shipped(SKILL);
    for needle in [
        "Never write one from memory",
        "Do not write anything until the user agrees",
        "Never edit `version` by hand",
        "Do not work around the guard",
        "Do not commit it yourself",
    ] {
        assert!(skill.contains(needle), "missing `{needle}`");
    }
}

#[test]
fn models_named_for_one_run_reach_the_planning_and_execution_skills() {
    for skill in ["ivar-plan-feature", "ivar-execute-approved-plan"] {
        let text = shipped(&format!("skills/{skill}/SKILL.md"));
        assert!(
            text.contains("--override-json '<policy>'"),
            "{skill} must pass on the models the human names for a run"
        );
    }
}

#[test]
fn configure_models_lists_the_codex_writer_versions_the_matrix_verified() {
    let skill = shipped(SKILL);
    assert!(skill.contains("Tested: codex-cli 0.179.0 and 0.180.0."));
    let routing = shipped(crate::execute_skill_text::ROUTING);
    let row = routing
        .lines()
        .find(|line| line.contains("| `claudeAgent` | `codex` | verified |"))
        .expect("the Codex writer row");
    for version in ["codex-cli 0.179.0", "codex-cli 0.180.0"] {
        assert!(row.contains(version), "the matrix lacks {version}");
    }
}
