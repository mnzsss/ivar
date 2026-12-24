//! Every shipped text that sends an agent to read code names the code graph
//! first. A subagent sees only its brief, and packet writers whose brief named
//! `git grep` alone never asked the graph once.

use super::catalog;

const REVIEW: &str = include_str!("../../../src/harness/commands/review.md");
const TOOL: &str = "`graph_explore` (the hall's ivar MCP tool)";
const CLI: &str = "`ivar graph explore <query>` without it";
const PATH_RULE: &str = "in the query: the path picks the tree, not the working directory";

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

/// A subagent may carry another feature's session, which wins over the folder
/// it works in: only a worktree path in the query picks the branch it reads.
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
        assert!(text.contains(PATH_RULE), "{name}");
        assert!(!text.contains("command from there"), "{name}");
    }
    assert_eq!(
        flat(REVIEW).matches(PATH_RULE).count(),
        2,
        "Standards and Spec briefs"
    );
}

/// The planner runs in the parent's session, and the child's branch is cut from
/// the parent's: an unpromoted repo is read there, never in the default checkout.
#[test]
fn a_child_planner_reads_an_unpromoted_repo_in_the_parents_worktree() {
    let planner = shipped("coordinate-subfeatures", "references/child-planner.md");
    assert!(planner.contains("has not promoted the repo yet, the parent's worktree of it"));
    assert!(!planner.contains("Read-only checkout"));
    assert!(!planner.contains("<default branch>"));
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
