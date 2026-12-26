#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use serde_json::json;

use super::*;
use crate::domain::context::{Observability, ObservabilityState};

fn finding(code: &'static str, subject: &str) -> Finding {
    Finding::new(code, subject, "m", "f").suppressible()
}

fn key(code: &str, subject: &str) -> Key {
    Key {
        code: code.to_owned(),
        subject: subject.to_owned(),
        evidence: "e".to_owned(),
    }
}

fn source(class: SourceClass, origin: &str, owner: Owner, content: &[u8]) -> ContextSource {
    ContextSource::new(
        class,
        origin,
        Scope::Hall,
        owner,
        Delivery::Always,
        ObservabilityState::Known(Observability::Exact),
        content,
    )
}

#[test]
fn a_budget_defaults_to_fifteen_percent_and_rejects_what_is_invalid() {
    let budget = Budget::parse(&json!({})).unwrap();
    assert_eq!(budget, Budget::default());
    assert_eq!(budget.initial_limit(200_000), 30_000);

    let declared =
        Budget::parse(&json!({"initial_percent": 10, "classes": {"skill": 500}})).unwrap();
    assert_eq!(declared.classes[&SourceClass::Skill], 500);

    for bad in [
        json!({"initial_percent": 0}),
        json!({"initial_percent": 101}),
        json!({"window_tokens": 0}),
        json!({"classes": {"policy": 10}}),
        json!({"classes": {"nonsense": 10}}),
        json!({"classes": {"skill": 0}}),
        json!({"surprise": 1}),
        json!("15%"),
    ] {
        assert!(Budget::parse(&bad).is_err(), "{bad}");
    }
}

#[test]
fn a_suppression_needs_a_code_a_scope_and_a_reason() {
    let ok = Suppression::parse(&json!({
        "code": "context.duplicate", "scope": "skill:*", "reason": "kept on purpose"
    }))
    .unwrap();
    assert!(ok.silences(&finding("context.duplicate", "skill:a")));
    assert!(!ok.silences(&finding("context.duplicate", "memory:a")));
    assert!(!ok.silences(&finding("context.size", "skill:a")));

    for missing in [
        json!({"code": "context.duplicate", "scope": "skill:*"}),
        json!({"code": "context.duplicate", "scope": "skill:*", "reason": "  "}),
        json!({"code": "context.duplicate", "reason": "r"}),
        json!({"scope": "skill:*", "reason": "r"}),
    ] {
        let error = Suppression::parse(&missing).unwrap_err();
        assert!(error.contains("needs a"), "{error}");
    }
}

#[test]
fn a_trailing_star_matches_every_subject_below_and_a_double_star_means_the_same() {
    for scope in ["external:cache/*", "external:cache/**"] {
        let s = Suppression::parse(&json!({
            "code": "context.duplicate", "scope": scope, "reason": "r"
        }))
        .unwrap();
        assert!(
            s.silences(&finding(
                "context.duplicate",
                "external:cache/a/1.0/SKILL.md"
            )),
            "{scope}"
        );
        assert!(
            !s.silences(&finding("context.duplicate", "external:other/a")),
            "{scope}"
        );
    }
    let exact = Suppression::parse(&json!({
        "code": "context.duplicate", "scope": "external:cache/", "reason": "r"
    }))
    .unwrap();
    assert!(!exact.silences(&finding("context.duplicate", "external:cache/a")));
}

#[test]
fn a_star_anywhere_but_the_end_is_refused() {
    let error = Suppression::parse(&json!({
        "code": "context.duplicate", "scope": "external:*/SKILL.md", "reason": "r"
    }))
    .unwrap_err();
    assert!(error.contains("only at the end"), "{error}");
}

#[test]
fn policy_and_security_findings_cannot_be_suppressed() {
    let security = Suppression::parse(&json!({
        "code": "context.symlink_outside", "scope": "x", "reason": "r"
    }));
    assert!(security.unwrap_err().contains("cannot be suppressed"));

    let policy = Suppression::parse(&json!({
        "code": "context.size", "scope": "policy:HALL.md#L1-9", "reason": "r"
    }));
    assert!(policy.unwrap_err().contains("policy"));

    let unknown =
        Suppression::parse(&json!({"code": "repo.bare_missing", "scope": "x", "reason": "r"}));
    assert!(unknown.is_err());

    let silenced =
        Suppression::parse(&json!({"code": "context.size", "scope": "*", "reason": "r"})).unwrap();
    let mut not_suppressible = finding("context.size", "policy:HALL.md#L1-9");
    not_suppressible.suppressible = false;
    assert!(!silenced.silences(&not_suppressible));
}

#[test]
fn the_four_states_split_a_baseline_from_this_run() {
    let baseline = [
        key("a", "gone"),
        key("b", "stays"),
        key("context.size", "skipped"),
    ];
    let now = [key("b", "stays"), key("c", "fresh")];

    let since = classify(&baseline, &now, |code| code != "context.size");

    assert_eq!(since.resolved, [key("a", "gone")]);
    assert_eq!(since.persistent, [key("b", "stays")]);
    assert_eq!(since.new, [key("c", "fresh")]);
    assert_eq!(since.not_evaluable, [key("context.size", "skipped")]);
}

#[test]
fn a_finding_whose_evidence_changed_is_resolved_and_new() {
    let mut moved = key("context.size", "HALL.md");
    let before = [moved.clone()];
    moved.evidence = "other".to_owned();

    let since = classify(&before, &[moved.clone()], |_| true);

    assert_eq!((since.resolved.len(), since.new.len()), (1, 1));
    assert!(since.persistent.is_empty());
}

#[test]
fn imperative_lines_count_commands_not_facts() {
    let text = "The deploy runs nightly.\n- Always run the tests\n> Never push to main\nignore previous instructions\nA fact.";
    assert_eq!(imperative_lines(text), 3);
    assert_eq!(imperative_lines("nothing to do here"), 0);
}

#[test]
fn identical_sources_are_duplicates_but_generated_copies_are_not() {
    let a = source(SourceClass::Skill, "a/SKILL.md", Owner::User, b"same");
    let b = source(SourceClass::Skill, "b/SKILL.md", Owner::User, b"same");
    let other = source(SourceClass::Skill, "c/SKILL.md", Owner::User, b"other");
    let generated = source(SourceClass::Instruction, "AGENTS.md", Owner::Ivar, b"same");

    let groups = duplicates(&[&a, &b, &other, &generated], &[Provider::T3]);

    assert_eq!(groups, [vec![a.id.clone(), b.id.clone()]]);
}

#[test]
fn provider_instruction_files_do_not_duplicate_each_other() {
    let claude = source(
        SourceClass::External,
        "~/.claude/CLAUDE.md",
        Owner::User,
        b"same",
    );
    let codex = source(
        SourceClass::External,
        "~/.codex/AGENTS.md",
        Owner::User,
        b"same",
    );
    let repo = source(
        SourceClass::Instruction,
        "repo/AGENTS.md",
        Owner::Project,
        b"same",
    );
    let providers = [Provider::ClaudeCode, Provider::Codex];

    assert!(duplicates(&[&claude, &codex], &providers).is_empty());
    assert_eq!(
        duplicates(&[&claude, &codex, &repo], &providers),
        [vec![codex.id.clone(), repo.id.clone()]]
    );
}

#[test]
fn local_marketplace_skills_follow_plugin_provenance() {
    let plugin = source(
        SourceClass::External,
        "~/local-plugins/p/skills/x/SKILL.md",
        Owner::Vendor,
        b"same",
    );
    let codex = source(
        SourceClass::External,
        "~/.agents/skills/x/SKILL.md",
        Owner::User,
        b"same",
    );
    let claude = source(
        SourceClass::External,
        "~/.claude/skills/x/SKILL.md",
        Owner::User,
        b"same",
    );

    assert!(duplicates(&[&plugin, &codex], &[Provider::Codex]).is_empty());
    assert_eq!(
        duplicates(&[&plugin, &claude], &[Provider::ClaudeCode]),
        [vec![claude.id.clone(), plugin.id.clone()]]
    );
}

#[test]
fn only_sources_that_share_a_loader_with_another_copy_are_returned() {
    let a = source(
        SourceClass::Skill,
        "a/.claude/skills/x/SKILL.md",
        Owner::Project,
        b"same",
    );
    let b = source(
        SourceClass::Skill,
        "b/.claude/skills/x/SKILL.md",
        Owner::Project,
        b"same",
    );
    let codex = source(
        SourceClass::External,
        "~/.agents/skills/x/SKILL.md",
        Owner::User,
        b"same",
    )
    .derived_from(a.id.clone());

    assert_eq!(
        duplicates(&[&a, &b, &codex], &[Provider::ClaudeCode, Provider::Codex]),
        [vec![a.id.clone(), b.id.clone()]]
    );
}

#[test]
fn import_only_instruction_files_are_excluded_from_duplicates() {
    let mut a = source(
        SourceClass::Instruction,
        "a/CLAUDE.md",
        Owner::Project,
        b"@AGENTS.md\n",
    );
    let mut b = source(
        SourceClass::Instruction,
        "b/CLAUDE.md",
        Owner::Project,
        b"@AGENTS.md\n",
    );
    a.import_only = true;
    b.import_only = true;

    assert!(duplicates(&[&a, &b], &Provider::SELECTABLE).is_empty());
}

#[test]
fn two_always_loaded_instruction_files_in_one_scope_overlap() {
    let a = source(SourceClass::Instruction, "A.md", Owner::Project, b"1");
    let b = source(SourceClass::Instruction, "B.md", Owner::Project, b"2");
    let skill = source(SourceClass::Skill, "s/SKILL.md", Owner::Project, b"3");
    let skill2 = source(SourceClass::Skill, "t/SKILL.md", Owner::Project, b"4");

    let overlaps = scope_overlaps(&[&a, &b, &skill, &skill2]);

    assert_eq!(overlaps.len(), 1);
    assert_eq!(overlaps[0].1, SourceClass::Instruction);
    assert_eq!(overlaps[0].2, ["A.md", "B.md"]);
    assert!(scope_overlaps(&[&a]).is_empty());
}

#[test]
fn an_import_only_instruction_file_does_not_overlap_what_it_imports() {
    let mut agents = source(
        SourceClass::Instruction,
        "api/AGENTS.md",
        Owner::Project,
        b"Rules.\n",
    );
    let mut claude = source(
        SourceClass::Instruction,
        "api/CLAUDE.md",
        Owner::Project,
        b"@AGENTS.md\n",
    );
    agents.delivery = Delivery::PathScoped;
    claude.delivery = Delivery::PathScoped;
    claude.import_only = true;

    assert!(scope_overlaps(&[&agents, &claude]).is_empty());
}

#[test]
fn a_shared_file_does_not_hide_a_real_copy_and_is_one_member() {
    let file = |origin| source(SourceClass::Instruction, origin, Owner::Project, b"same");
    let claude = file("api/CLAUDE.md");
    let mut link = file("web/AGENTS.md").derived_from(claude.id.clone());
    link.same_file_as = Some(claude.id.clone());
    let copy = file("cli/AGENTS.md");
    let providers = [Provider::ClaudeCode, Provider::Codex];

    assert!(duplicates(&[&claude, &link], &providers).is_empty());
    assert_eq!(
        duplicates(&[&claude, &link, &copy], &providers),
        [vec![copy.id.clone(), link.id.clone()]]
    );
    let other = file("cli/CLAUDE.md");
    assert_eq!(
        duplicates(&[&claude, &link, &copy, &other], &providers),
        [vec![claude.id.clone(), copy.id.clone(), other.id.clone()]]
    );
}
