#![allow(clippy::expect_used, clippy::indexing_slicing)]

use std::fmt::Write as _;

use super::super::source::{Delivery, ObservabilityState, Scope};
use super::*;

/// `count` numbered lines, the last `changed` of them ending with `seed`.
fn text(count: usize, changed: usize, seed: &str) -> String {
    let mut out = String::new();
    for n in 0..count {
        let end = if n >= count - changed { seed } else { "" };
        let _ = writeln!(out, "line {n} {end}");
    }
    out
}

fn file(origin: &str, content: &str) -> (ContextSource, Lines) {
    let source = ContextSource::new(
        SourceClass::Instruction,
        origin,
        Scope::Hall,
        Owner::Project,
        Delivery::Always,
        ObservabilityState::Unknown {
            reason: "test".to_owned(),
        },
        content.as_bytes(),
    );
    (source, lines_of(content))
}

fn run(files: &[(ContextSource, Lines)], providers: &[Provider]) -> Vec<NearDuplicate> {
    let sources: Vec<&ContextSource> = files.iter().map(|(s, _)| s).collect();
    let lines = files
        .iter()
        .map(|(s, lines)| (s.id.clone(), lines.clone()))
        .collect();
    near_duplicates(&sources, &lines, providers)
}

fn claude(files: &[(ContextSource, Lines)]) -> Vec<NearDuplicate> {
    run(files, &[Provider::ClaudeCode])
}

fn group(files: &[&(ContextSource, Lines)], percent: usize) -> NearDuplicate {
    NearDuplicate {
        ids: files.iter().map(|(s, _)| s.id.clone()).collect(),
        percent,
    }
}

#[test]
fn the_share_of_distinct_lines_decides() {
    let files = [
        file("a/CLAUDE.md", &text(40, 4, "a")),
        file("b/CLAUDE.md", &text(40, 4, "b")),
    ];
    assert_eq!(claude(&files), [group(&[&files[0], &files[1]], 81)]);

    let files = [
        file("a/CLAUDE.md", &text(40, 5, "a")),
        file("b/CLAUDE.md", &text(40, 5, "b")),
    ];
    assert_eq!(claude(&files), []);
}

#[test]
fn short_identical_and_generated_files_are_left_out() {
    let short = [
        file("a/CLAUDE.md", &text(9, 1, "a")),
        file("b/CLAUDE.md", &text(9, 1, "b")),
    ];
    assert_eq!(claude(&short), []);

    let identical = [
        file("a/CLAUDE.md", &text(40, 0, "")),
        file("b/CLAUDE.md", &text(40, 0, "")),
    ];
    assert_eq!(claude(&identical), []);

    for owner in [Owner::Ivar, Owner::Vendor] {
        let mut files = [
            file("a/CLAUDE.md", &text(40, 0, "")),
            file("b/CLAUDE.md", &text(40, 1, "b")),
        ];
        files[1].0.owner = owner;
        assert_eq!(claude(&files), [], "{owner:?}");
    }
}

#[test]
fn a_file_another_scope_lists_is_compared_once() {
    let a = file("a/CLAUDE.md", &text(40, 0, ""));
    let mut b = file("b/CLAUDE.md", &text(40, 0, ""));
    b.0.same_file_as = Some(a.0.id.clone());
    let c = file("c/CLAUDE.md", &text(40, 1, "c"));
    let expected = group(&[&a, &c], 95);

    assert_eq!(claude(&[b, a, c]), [expected]);
}

#[test]
fn a_copy_is_compared_for_the_provider_that_loads_it() {
    let claude = file("a/.claude/skills/x/SKILL.md", &text(40, 0, ""));
    let mut agents = file("a/.agents/skills/x/SKILL.md", &text(40, 0, ""));
    agents.0.derived_from = Some(claude.0.id.clone());
    let near = file("b/.agents/skills/y/SKILL.md", &text(40, 1, "y"));
    let expected = group(&[&agents, &near], 95);

    assert_eq!(
        run(
            &[claude, agents, near],
            &[Provider::ClaudeCode, Provider::Codex]
        ),
        [expected]
    );
}

#[test]
fn a_shared_file_is_compared_under_the_name_a_provider_loads() {
    let api = file("api/AGENTS.md", &text(40, 0, ""));
    let mut web = file("web/CLAUDE.md", &text(40, 0, ""));
    web.0.same_file_as = Some(api.0.id.clone());
    web.0.derived_from = Some(api.0.id.clone());
    let near = file("c/CLAUDE.md", &text(40, 1, "c"));
    let expected = group(&[&near, &web], 95);

    assert_eq!(claude(&[api, web, near]), [expected]);
}

#[test]
fn a_file_is_never_compared_with_itself() {
    let region = file("HALL.md", &text(40, 0, ""));
    let mut whole = file("web/CLAUDE.md", &text(41, 0, ""));
    whole.0.same_file_as = Some(region.0.id.clone());

    assert_eq!(claude(&[region, whole]), []);
}

/// `HALL.md` split into a small policy block and a large body, and a repo's
/// link to it, which names only the policy block.
fn hall_and_a_link_to_it() -> [(ContextSource, Lines); 3] {
    let policy_text = "Never push.\n";
    let body_text = text(40, 0, "");
    let mut policy = file("HALL.md", policy_text);
    policy.0.class = SourceClass::Policy;
    policy.0.id = SourceId::new(SourceClass::Policy, "HALL.md#L1-1");
    let mut body = file("HALL.md", &body_text);
    body.0.id = SourceId::new(SourceClass::Instruction, "HALL.md#L2-41");
    let mut link = file("web/CLAUDE.md", &format!("{policy_text}{body_text}"));
    link.0.scope = Scope::Repo("web".to_owned());
    link.0.same_file_as = Some(policy.0.id.clone());
    link.0.derived_from = Some(policy.0.id.clone());
    [policy, body, link]
}

#[test]
fn a_region_is_never_compared_with_a_link_to_its_file() {
    assert_eq!(claude(&hall_and_a_link_to_it()), []);
}

#[test]
fn a_file_close_to_a_region_and_to_a_link_lists_the_region() {
    let [policy, body, link] = hall_and_a_link_to_it();
    let near = file("api/CLAUDE.md", &text(40, 1, "api"));
    let found = claude(&[policy, body.clone(), link, near.clone()]);

    assert_eq!(found, [group(&[&body, &near], 92)]);
}

#[test]
fn copies_two_providers_compare_are_listed_once() {
    let first = file("a/.claude/skills/x/SKILL.md", &text(40, 0, ""));
    let mut copy = file("a/.agents/skills/x/SKILL.md", &text(40, 0, ""));
    copy.0.derived_from = Some(first.0.id.clone());
    // An imported file, which every provider loads.
    let near = file("a/rules.md", &text(40, 1, "r"));
    let expected = group(&[&first, &near], 95);

    assert_eq!(
        run(
            &[copy, first, near],
            &[Provider::ClaudeCode, Provider::Codex]
        ),
        [expected]
    );
}

#[test]
fn only_files_one_provider_loads_together_are_compared() {
    let files = [
        file("a/CLAUDE.md", &text(40, 0, "")),
        file("b/AGENTS.md", &text(40, 1, "b")),
    ];
    assert_eq!(run(&files, &[Provider::ClaudeCode, Provider::Codex]), []);
}

#[test]
fn files_linked_by_pairs_are_one_group() {
    let files = [
        file("a/CLAUDE.md", &text(40, 2, "a")),
        file("b/CLAUDE.md", &text(40, 2, "b")),
        file("c/CLAUDE.md", &text(40, 4, "c")),
    ];
    assert_eq!(
        claude(&files),
        [group(&[&files[0], &files[1], &files[2]], 81)]
    );
}
