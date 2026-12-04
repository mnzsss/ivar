//! A comment that sends the reader to a document must send them to
//! one that exists. Deleting or renaming a doc without its citations leaves
//! the next reader, human or agent, following a dead pointer.
#![allow(clippy::unwrap_used)]

use std::path::Path;

/// This repo's own documentation trees. Other `docs/…` paths in the code are
/// hall pages or test fixtures, not citations.
const DOC_TREES: &[&str] = &[
    "docs/architecture/",
    "docs/adr/",
    "docs/reference/",
    "docs/guides/",
];

/// Every cited document in the comment lines of `text`: a path under one of
/// [`DOC_TREES`], or a root `ARCHITECTURE.md`/`CONTRIBUTING.md`. Provider
/// instruction files (`CLAUDE.md`, `AGENTS.md`) are file names ivar writes,
/// not citations, so they are not matched.
fn citations(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in text
        .lines()
        .filter(|line| line.trim_start().starts_with("//"))
    {
        for root in ["ARCHITECTURE.md", "CONTRIBUTING.md"] {
            if line.contains(root) {
                found.push(root.to_owned());
            }
        }
        for tree in DOC_TREES {
            found.extend(paths_under(line, tree));
        }
    }
    found
}

fn paths_under(line: &str, tree: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find(tree) {
        let tail = &rest[start..];
        let end = tail
            .find(|c: char| !(c.is_ascii_alphanumeric() || "/._-".contains(c)))
            .unwrap_or(tail.len());
        let path = tail[..end].trim_end_matches('.');
        if path.ends_with(".md") {
            found.push(path.to_owned());
        }
        rest = &tail[end.max(1)..];
    }
    found
}

#[test]
fn the_citation_scan_finds_doc_paths() {
    assert_eq!(
        citations(
            "// see docs/architecture/seams.md, seam 4, and ARCHITECTURE.md.\n\
             let page = \"docs/memory/gotcha/a.md\"; // a hall page, not a citation\n\
             let fixture = \"docs/adr/0001-x.md\";\n"
        ),
        ["ARCHITECTURE.md", "docs/architecture/seams.md"]
    );
}

#[test]
fn every_cited_doc_exists() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut missing = Vec::new();
    let mut stack = vec![manifest.join("src"), manifest.join("tests")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                for cited in citations(&text) {
                    if !manifest.join(&cited).is_file() {
                        missing.push(format!(
                            "{}: {cited}",
                            path.strip_prefix(manifest).unwrap().display()
                        ));
                    }
                }
            }
        }
    }
    missing.sort();
    missing.dedup();
    assert!(
        missing.is_empty(),
        "cited documents that do not exist:\n  {}",
        missing.join("\n  ")
    );
}
