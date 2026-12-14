//! The instruction files the scan reads from the user's home.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use camino::Utf8Path;

use crate::action::context::scan::walk;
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
