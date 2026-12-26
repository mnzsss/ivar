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
