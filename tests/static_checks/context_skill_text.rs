//! Text checks over the shipped `ivar-context` skill.

#![allow(clippy::panic)]

use crate::shipped::shipped;

#[test]
fn context_skill_raises_hypotheses_and_never_resolves_or_edits() {
    let skill = shipped("skills/ivar-context/SKILL.md");
    assert!(skill.starts_with("---\nname: ivar-context\n"), "{skill}");
    for needle in [
        "context.conflict",
        "context.scope_too_broad",
        "context.stale_semantic",
        "hypotheses",
        "confidence",
        "schema_version",
        "layer: \"semantic\"",
        "ivar doctor --semantic",
        "ivar context optimize",
        "unresolved",
        "no proposal edits or deletes a decision page",
        "never propose an edit to it",
    ] {
        assert!(
            skill
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains(needle),
            "missing `{needle}`"
        );
    }
}

#[test]
fn context_skill_names_no_proposal_format_of_its_own() {
    let skill = shipped("skills/ivar-context/SKILL.md");
    assert!(skill.contains("the format of `ivar context optimize`"));
    assert!(!skill.contains("schema_version: 2"));
}
