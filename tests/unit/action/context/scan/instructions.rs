//! The instruction files the scan reads from the user's home.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use camino::Utf8Path;

use crate::action::context::scan::{Why, walk, walk_with_store};
use crate::domain::context::diagnosis::scope_overlaps;
use crate::domain::context::{ContextSource, Entry, TokenRange, by_class};
use crate::domain::context::{Delivery, Part, Scope, SourceClass};
use crate::store::layout::Layout;
use crate::test_support::hall_root;

fn write(path: &Utf8Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn user_instruction_files_and_their_imports_are_external_user_sources() {
    let (_g, root) = hall_root();
    let (_h, home) = hall_root();
    write(&home.join(".claude/CLAUDE.md"), "Mine.\n@RTK.md\n");
    write(&home.join(".claude/RTK.md"), "Use rtk.\n");
    write(&home.join(".codex/AGENTS.md"), "Codex rules.\n");

    let scan = walk(&Layout::at(root), &[], Some(&home));

    // `../` origins are files above the hall, which the machine may have.
    let user: Vec<_> = scan
        .items
        .iter()
        .filter(|i| i.source.scope == Scope::User && !i.source.origin.starts_with("../"))
        .collect();
    let origins: Vec<_> = user.iter().map(|i| i.source.origin.as_str()).collect();
    assert_eq!(
        origins,
        [
            ".claude/CLAUDE.md",
            ".claude/CLAUDE.md@RTK.md",
            ".codex/AGENTS.md"
        ]
    );
    for item in user {
        assert_eq!(item.source.class, SourceClass::External);
        assert_eq!(item.source.delivery, Delivery::Always);
        assert_eq!(item.parts.len(), 1);
        assert_eq!(item.parts[0].0, Part::Whole);
    }
}

#[test]
fn without_a_home_there_is_no_user_instruction_source() {
    let (_g, root) = hall_root();

    let scan = walk(&Layout::at(root), &[], None);

    assert!(
        scan.items
            .iter()
            .all(|i| i.source.scope != Scope::User || i.source.origin.starts_with("../"))
    );
    assert!(scan.broken_imports.is_empty());
}

#[test]
fn a_missing_import_of_a_user_file_is_a_broken_import() {
    let (_g, root) = hall_root();
    let (_h, home) = hall_root();
    write(&home.join(".claude/CLAUDE.md"), "@gone.md\n");

    let scan = walk(&Layout::at(root), &[], Some(&home));

    let broken: Vec<_> = scan
        .broken_imports
        .iter()
        .map(|b| (b.origin.as_str(), b.target.as_str()))
        .collect();
    assert_eq!(broken, [(".claude/CLAUDE.md", "gone.md")]);
}

#[test]
fn a_home_relative_import_resolves_against_the_home() {
    let (_g, root) = hall_root();
    let (_h, home) = hall_root();
    write(&home.join(".claude/CLAUDE.md"), "@~/notes/rules.md\n");
    write(&home.join("notes/rules.md"), "Shared rules.\n");

    let scan = walk(&Layout::at(root.clone()), &[], Some(&home));

    assert!(scan.broken_imports.is_empty(), "{:?}", scan.broken_imports);
    assert!(
        scan.items
            .iter()
            .any(|i| i.source.origin == ".claude/CLAUDE.md@~/notes/rules.md")
    );

    // Without a home a `~/` import cannot be resolved: it is skipped, never broken.
    let worktree = root.join(".ivar/repos/api/main");
    write(&worktree.join("AGENTS.md"), "@~/notes/rules.md\n");
    let hall_only = walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);
    assert!(
        hall_only.broken_imports.is_empty(),
        "{:?}",
        hall_only.broken_imports
    );
}

/// home-manager links user files into the store: those are read, every other
/// outside target is still left out.
#[cfg(unix)]
#[test]
fn user_files_linked_into_the_store_are_read_and_other_outside_links_are_not() {
    use std::os::unix::fs::symlink;
    let (_g, root) = hall_root();
    let (_h, home) = hall_root();
    let (_s, store) = hall_root();
    let (_o, outside) = hall_root();
    write(&store.join("abc-CLAUDE.md"), "Mine.\n");
    write(&store.join("abc-skill/SKILL.md"), "---\nname: a\n---\nA\n");
    write(&store.join("abc-SKILL.md"), "---\nname: b\n---\nB\n");
    write(&outside.join("AGENTS.md"), "Elsewhere.\n");
    std::fs::create_dir_all(home.join(".claude/skills/b")).unwrap();
    std::fs::create_dir_all(home.join(".codex")).unwrap();
    symlink(store.join("abc-CLAUDE.md"), home.join(".claude/CLAUDE.md")).unwrap();
    symlink(store.join("abc-skill"), home.join(".claude/skills/a")).unwrap();
    symlink(
        store.join("abc-SKILL.md"),
        home.join(".claude/skills/b/SKILL.md"),
    )
    .unwrap();
    symlink(outside.join("AGENTS.md"), home.join(".codex/AGENTS.md")).unwrap();

    let scan = walk_with_store(&Layout::at(root), &[], Some(&home), &store);

    let mut origins: Vec<_> = scan
        .items
        .iter()
        .filter(|i| i.source.scope == Scope::User && !i.source.origin.starts_with("../"))
        .map(|i| i.source.origin.as_str())
        .collect();
    origins.sort_unstable();
    assert_eq!(
        origins,
        [
            ".claude/CLAUDE.md",
            ".claude/skills/a/SKILL.md",
            ".claude/skills/b/SKILL.md"
        ]
    );
    let excluded: Vec<_> = scan
        .exclusions
        .iter()
        .filter(|e| !e.path.starts_with("../"))
        .map(|e| (e.path.as_str(), e.why))
        .collect();
    assert_eq!(excluded, [(".codex/AGENTS.md", Why::OutsideRoots)]);
}

/// A directory above the hall is the user's too, so its instruction file may
/// link into the store.
#[cfg(unix)]
#[test]
fn a_parent_instruction_file_linked_into_the_store_is_read() {
    use std::os::unix::fs::symlink;
    let (_p, parent) = hall_root();
    let (_h, home) = hall_root();
    let (_s, store) = hall_root();
    let root = parent.join("hall");
    std::fs::create_dir_all(&root).unwrap();
    write(&store.join("abc-CLAUDE.md"), "Above.\n");
    symlink(store.join("abc-CLAUDE.md"), parent.join("CLAUDE.md")).unwrap();

    let scan = walk_with_store(&Layout::at(root), &[], Some(&home), &store);

    assert!(
        scan.items.iter().any(|i| i.source.origin == "../CLAUDE.md"),
        "{:?}",
        scan.exclusions
    );
    assert!(!scan.exclusions.iter().any(|e| e.path == "../CLAUDE.md"));
}

/// The store is allowed for the user's files only: what the hall or a repo
/// links or imports from it stays outside the roots.
#[cfg(unix)]
#[test]
fn hall_and_repo_files_do_not_follow_links_into_the_store() {
    use std::os::unix::fs::symlink;
    let (_g, root) = hall_root();
    let (_h, home) = hall_root();
    let (_r, repo) = hall_root();
    let (_s, store) = hall_root();
    write(&store.join("abc-AGENTS.md"), "From the store.\n");
    write(
        &store.join("abc-settings.json"),
        r#"{"enabledPlugins":{"p@m":true}}"#,
    );
    write(
        &home.join(".claude/plugins/installed_plugins.json"),
        &format!(r#"{{"plugins":{{"p@m":[{{"installPath":"{home}/plugin"}}]}}}}"#),
    );
    write(&home.join("plugin/s/SKILL.md"), "---\nname: s\n---\nS\n");
    write(&root.join("HALL.md"), "Hall.\n");
    write(
        &repo.join("CLAUDE.md"),
        &format!("Repo.\n@{store}/abc-AGENTS.md\n"),
    );
    symlink(store.join("abc-AGENTS.md"), repo.join("AGENTS.md")).unwrap();
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    symlink(
        store.join("abc-settings.json"),
        root.join(".claude/settings.local.json"),
    )
    .unwrap();

    let scan = walk_with_store(
        &Layout::at(root.clone()),
        &[("api".to_owned(), repo)],
        Some(&home),
        &store,
    );

    assert!(
        scan.items
            .iter()
            .all(|i| !i.parts.iter().any(|(_, t)| t == "From the store.\n")),
        "a hall or repo file was read from the store"
    );
    assert!(
        scan.items
            .iter()
            .all(|i| !i.source.origin.ends_with("plugin/s/SKILL.md")),
        "the hall's settings were read from the store"
    );
    let excluded: Vec<_> = scan
        .exclusions
        .iter()
        .filter(|e| !e.path.starts_with("../"))
        .map(|e| (e.path.clone(), e.why))
        .collect();
    assert_eq!(
        excluded,
        [
            ("api/AGENTS.md".to_owned(), Why::OutsideRoots),
            ("api/CLAUDE.md@abc-AGENTS.md".to_owned(), Why::OutsideRoots),
            (
                root.join(".claude/settings.local.json").into_string(),
                Why::OutsideRoots
            ),
        ]
    );
}

#[test]
fn repo_instruction_files_are_loaded_on_use_and_still_overlap() {
    let (_g, root) = hall_root();
    let worktree = root.join(".ivar/repos/api/main");
    write(&worktree.join("AGENTS.md"), "Repo rules.\n");
    write(&worktree.join("CLAUDE.md"), "Claude rules.\n");

    let scan = walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);

    let items: Vec<_> = scan
        .items
        .iter()
        .filter(|i| i.source.origin.starts_with("api/"))
        .collect();
    assert_eq!(items.len(), 2);
    for item in &items {
        assert_eq!(item.source.delivery, Delivery::PathScoped);
        assert_eq!(item.parts[0].0, Part::Body);
    }

    let entries: Vec<Entry> = items
        .iter()
        .map(|i| Entry {
            source: i.source.clone(),
            part: i.parts[0].0,
            bytes: i.parts[0].1.len() as u64,
            tokens: TokenRange::ZERO,
        })
        .collect();
    let total = by_class(&entries)[0];
    assert_eq!((total.bytes, total.on_demand_bytes), (0, 26));

    let sources: Vec<&ContextSource> = items.iter().map(|i| &i.source).collect();
    let overlaps = scope_overlaps(&sources);
    assert_eq!(overlaps.len(), 1);
    assert_eq!(overlaps[0].2, ["api/AGENTS.md", "api/CLAUDE.md"]);
}
