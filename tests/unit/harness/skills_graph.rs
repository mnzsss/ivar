//! Every shipped text that sends an agent to read code names the code graph
//! first. A subagent sees only its brief, and packet writers whose brief named
//! `git grep` alone never asked the graph once.

use super::catalog;

const REVIEW: &str = include_str!("../../../src/harness/commands/review.md");
const TOOL: &str = "`graph_explore` (the hall's ivar MCP tool)";
const CLI: &str = "`ivar graph explore <query>` without it";

/// Whitespace collapsed, so a rewrap never breaks a phrase check.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn shipped(id: &str, path: &str) -> String {
    catalog()
        .iter()
        .find(|skill| skill.id == id)
        .and_then(|skill| skill.files.iter().find(|file| file.path == path))
        .map(|file| flat(file.content))
        .unwrap_or_default()
}

#[test]
fn every_text_that_explores_code_names_the_graph_tool_and_its_cli() {
    for (id, path) in [
        ("plan-feature", "SKILL.md"),
        ("plan-feature", "references/packet-brief.md"),
        ("plan-feature", "references/plan-template.md"),
        ("plan-feature", "references/task-template.md"),
        ("coordinate-subfeatures", "SKILL.md"),
        ("coordinate-subfeatures", "references/child-planner.md"),
        ("execute-approved-plan", "SKILL.md"),
        ("execute-approved-plan", "references/subagent.md"),
        ("execute-approved-plan", "references/codex-cli-review.md"),
        ("investigate-problems-and-scope-changes", "SKILL.md"),
    ] {
        let text = shipped(id, path);
        assert!(text.contains(TOOL), "{id}/{path}");
        assert!(text.contains(CLI), "{id}/{path}");
    }
    let review = flat(REVIEW);
    assert_eq!(review.matches(TOOL).count(), 2, "Standards and Spec briefs");
    assert_eq!(review.matches(CLI).count(), 2, "Standards and Spec briefs");
}

/// A subagent has no session, so the graph answers from the default branch
/// unless the tool's query names the worktree or the command runs in it.
#[test]
fn briefs_for_code_on_a_branch_say_how_to_read_that_branch() {
    for (name, text) in [
        (
            "packet brief",
            shipped("plan-feature", "references/packet-brief.md"),
        ),
        ("plan review", shipped("plan-feature", "SKILL.md")),
        (
            "child planner",
            shipped("coordinate-subfeatures", "references/child-planner.md"),
        ),
        (
            "parent review",
            shipped("coordinate-subfeatures", "SKILL.md"),
        ),
        (
            "implementer",
            shipped("execute-approved-plan", "references/subagent.md"),
        ),
        (
            "review barrier",
            shipped("execute-approved-plan", "SKILL.md"),
        ),
        (
            "codex review",
            shipped("execute-approved-plan", "references/codex-cli-review.md"),
        ),
    ] {
        assert!(text.contains("in the tool's query, or"), "{name}");
        assert!(
            text.contains("from there: otherwise the answer can come from"),
            "{name}"
        );
    }
    let rule = "in the tool's query, or run the command from there: otherwise the answer can come \
                from the default branch";
    assert_eq!(
        flat(REVIEW).matches(rule).count(),
        2,
        "Standards and Spec briefs"
    );
}

#[test]
fn packets_find_readers_with_the_graph_and_prove_them_with_grep() {
    let brief = shipped("plan-feature", "references/packet-brief.md");
    assert!(brief.contains("**The graph finds, `git grep -n` proves.**"));
    assert!(brief.contains("comes from a `git grep -n` whose output is in the packet"));
    assert!(brief.contains("the graph finds them, and a pasted `git grep -n` proves them"));

    let criterion = "no caller that `graph_explore` (or `ivar graph explore <query>`) \
                     reports for the symbol is missing from it";
    for path in ["SKILL.md", "references/task-template.md"] {
        assert!(shipped("plan-feature", path).contains(criterion), "{path}");
    }
}

#[test]
fn an_implementer_may_always_query_the_graph_and_the_memory() {
    let brief = shipped("execute-approved-plan", "references/subagent.md");
    assert!(brief.contains("Always allowed: read-only graph and memory queries"));
}
