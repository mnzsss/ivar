//! Files that more than one scope reaches.
#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::panic)]

use std::os::unix::fs::symlink;

use camino::{Utf8Path, Utf8PathBuf};

use crate::action::context::scan::{Scan, walk};
use crate::domain::context::{ContextSource, Delivery, Owner, Scope, SourceClass, counted};
use crate::store::layout::Layout;
use crate::test_support::hall_root;

fn write(path: &Utf8Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn link(original: &Utf8Path, at: &Utf8Path) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    symlink(original, at).unwrap();
}

fn worktree(root: &Utf8Path, repo: &str) -> Utf8PathBuf {
    root.join(".ivar/repos").join(repo).join("main")
}

fn walk_repos(root: &Utf8Path, home: Option<&Utf8Path>) -> Scan {
    let repos: Vec<_> = ["api", "web"]
        .map(|name| (name.to_owned(), worktree(root, name)))
        .into();
    walk(&Layout::at(root.to_owned()), &repos, home)
}

fn sources(scan: &Scan) -> Vec<ContextSource> {
    scan.items.iter().map(|item| item.source.clone()).collect()
}

fn source<'a>(sources: &'a [ContextSource], origin: &str) -> &'a ContextSource {
    sources
        .iter()
        .find(|s| s.origin == origin)
        .unwrap_or_else(|| panic!("no {origin} in {sources:?}"))
}

fn is_counted(sources: &[ContextSource], origin: &str) -> bool {
    counted(sources).iter().any(|s| s.origin == origin)
}

/// `web`'s source of `file` points at `api`'s, which is the one that counts.
fn assert_counted_once(sources: &[ContextSource], file: &str) {
    let (api, web) = (format!("api/{file}"), format!("web/{file}"));
    let first = source(sources, &api);
    let second = source(sources, &web);
    assert_eq!(second.scope, Scope::Repo("web".to_owned()));
    assert_eq!(second.derived_from.as_ref(), Some(&first.id));
    assert_eq!(second.same_file_as.as_ref(), Some(&first.id));
    assert_eq!(first.derived_from, None);
    assert_eq!(first.same_file_as, None);
    assert!(is_counted(sources, &api));
    assert!(!is_counted(sources, &web));
}

#[test]
fn a_file_two_repos_import_is_listed_in_both_and_counted_once() {
    let (_g, root) = hall_root();
    write(&root.join("shared/rules.md"), "Rules.\n@deep.md\n");
    write(&root.join("shared/deep.md"), "Deep.\n");
    for repo in ["api", "web"] {
        write(
            &worktree(&root, repo).join("CLAUDE.md"),
            "@../../../../shared/rules.md\n",
        );
    }

    let sources = sources(&walk_repos(&root, None));

    assert_counted_once(&sources, "CLAUDE.md@../../../../shared/rules.md");
    assert_counted_once(&sources, "CLAUDE.md@../../../../shared/rules.md@deep.md");
}

#[test]
fn an_instruction_file_two_repos_link_is_listed_in_both_and_counted_once() {
    let (_g, root) = hall_root();
    write(&root.join("shared/AGENTS.md"), "Rules.\n");
    for repo in ["api", "web"] {
        link(
            &root.join("shared/AGENTS.md"),
            &worktree(&root, repo).join("AGENTS.md"),
        );
    }

    let sources = sources(&walk_repos(&root, None));

    assert_counted_once(&sources, "AGENTS.md");
}

#[test]
fn the_source_loaded_at_session_start_is_the_one_that_counts() {
    let (_g, root) = hall_root();
    let (_h, home) = hall_root();
    write(&home.join(".claude/CLAUDE.md"), "@mine.md\n");
    write(&home.join(".claude/mine.md"), "Mine.\n");
    write(
        &worktree(&root, "api").join("CLAUDE.md"),
        &format!("@{}\n", home.join(".claude/mine.md")),
    );

    let sources = sources(&walk_repos(&root, Some(&home)));

    let user = source(&sources, ".claude/CLAUDE.md@mine.md");
    let repo = source(&sources, "api/CLAUDE.md@mine.md");
    assert_eq!(repo.derived_from.as_ref(), Some(&user.id));
    assert!(is_counted(&sources, ".claude/CLAUDE.md@mine.md"));
    assert!(!is_counted(&sources, "api/CLAUDE.md@mine.md"));
}

#[test]
fn a_file_reached_twice_in_one_repo_is_listed_once() {
    let (_g, root) = hall_root();
    let api = worktree(&root, "api");
    write(&api.join("CLAUDE.md"), "@AGENTS.md\n@rules.md\n");
    write(&api.join("AGENTS.md"), "@rules.md\n");
    write(&api.join("rules.md"), "Rules.\n");

    let scan = walk_repos(&root, None);

    let mut origins: Vec<_> = scan
        .items
        .iter()
        .filter(|i| i.source.scope == Scope::Repo("api".to_owned()))
        .map(|i| i.source.origin.as_str())
        .collect();
    origins.sort_unstable();
    assert_eq!(
        origins,
        ["api/AGENTS.md", "api/AGENTS.md@rules.md", "api/CLAUDE.md"]
    );
}

fn broken_origins(scan: &Scan) -> Vec<&str> {
    scan.broken_imports
        .iter()
        .map(|b| b.origin.as_str())
        .collect()
}

#[test]
fn a_missing_import_is_reported_once_per_missing_file() {
    let (_g, root) = hall_root();
    write(&root.join("shared/rules.md"), "@gone.md\n");
    for repo in ["api", "web"] {
        write(
            &worktree(&root, repo).join("CLAUDE.md"),
            "@../../../../shared/rules.md\n",
        );
    }

    let scan = walk_repos(&root, None);

    assert_eq!(
        broken_origins(&scan),
        ["api/CLAUDE.md@../../../../shared/rules.md"]
    );

    for repo in ["api", "web"] {
        let worktree = worktree(&root, repo);
        link(
            &root.join("shared/rules.md"),
            &worktree.join("docs/rules.md"),
        );
        write(&worktree.join("CLAUDE.md"), "@docs/rules.md\n");
    }

    let scan = walk_repos(&root, None);

    assert_eq!(
        broken_origins(&scan),
        ["api/CLAUDE.md@docs/rules.md", "web/CLAUDE.md@docs/rules.md"]
    );
}

#[test]
fn a_skill_two_repos_link_counts_in_each() {
    let (_g, root) = hall_root();
    write(
        &root.join("shared/review/SKILL.md"),
        "---\nname: review\n---\nReview.\n",
    );
    for repo in ["api", "web"] {
        link(
            &root.join("shared/review"),
            &worktree(&root, repo).join(".claude/skills/review"),
        );
    }

    let sources = sources(&walk_repos(&root, None));

    let api = "api/.claude/skills/review/SKILL.md";
    let web = "web/.claude/skills/review/SKILL.md";
    let second = source(&sources, web);
    assert_eq!(
        second.same_file_as.as_ref(),
        Some(&source(&sources, api).id)
    );
    assert_eq!(second.derived_from, None);
    assert!(is_counted(&sources, api));
    assert!(is_counted(&sources, web));
}

#[test]
fn what_hall_md_imports_is_listed_and_loaded_at_session_start() {
    let (_g, root) = hall_root();
    write(&root.join("HALL.md"), "@rules/hall.md\n@rules/gone.md\n");
    write(&root.join("rules/hall.md"), "Hall rules.\n@deep.md\n");
    write(&root.join("rules/deep.md"), "Deep.\n@../HALL.md\n");
    write(
        &worktree(&root, "api").join("CLAUDE.md"),
        "@../../../../rules/hall.md\n",
    );

    let scan = walk_repos(&root, None);
    let sources = sources(&scan);

    let hall = source(&sources, "HALL.md@rules/hall.md");
    assert_eq!(hall.id.to_string(), "instruction:HALL.md@rules/hall.md");
    assert_eq!(hall.class, SourceClass::Instruction);
    assert_eq!(hall.scope, Scope::Hall);
    assert_eq!(hall.delivery, Delivery::Always);
    assert_eq!(hall.owner, Owner::Project);
    assert!(is_counted(&sources, "HALL.md@rules/hall.md@deep.md"));
    let repo = source(&sources, "api/CLAUDE.md@../../../../rules/hall.md");
    assert_eq!(repo.derived_from.as_ref(), Some(&hall.id));
    assert_eq!(broken_origins(&scan), ["HALL.md"]);
    assert!(
        sources
            .iter()
            .all(|s| s.origin != "HALL.md@rules/hall.md@deep.md@../HALL.md")
    );
    let through_repo = "api/CLAUDE.md@../../../../rules/hall.md@deep.md@../HALL.md";
    source(&sources, through_repo);
    assert!(!is_counted(&sources, through_repo));
}

#[test]
fn an_import_line_in_a_code_block_imports_nothing() {
    let (_g, root) = hall_root();
    let hall_md = "\
```md
@rules/example.md
```
- ~~~
  @rules/listed.md
  ```
  ~~~
```inline```
@rules/hall.md
````
```
@rules/unclosed.md
";
    write(&root.join("HALL.md"), hall_md);
    write(&root.join("rules/hall.md"), "Hall rules.\n");

    let scan = walk_repos(&root, None);

    assert!(broken_origins(&scan).is_empty());
    let hall = source(&sources(&scan), "HALL.md@rules/hall.md").id.clone();
    let lines: Vec<_> = scan
        .hall_imports
        .iter()
        .map(|(id, lines)| (id.clone(), lines.iter().copied().collect::<Vec<_>>()))
        .collect();
    assert_eq!(lines, [(hall, vec![9])]);
}
