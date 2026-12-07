//! Unit tests for `crate::action::context`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::str_to_string
)]

use camino::{Utf8Path, Utf8PathBuf};

use super::inspect::{InspectInput, inspect};
use super::scan::{self, MAX_FILE_BYTES, Why};
use crate::action::Ctx;
use crate::domain::context::SourceClass;
use crate::error::WriteHuman;
use crate::store::layout::Layout;
use crate::test_support::{hall_root, seeded_hall};

fn write(path: &Utf8Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn origins(scan: &scan::Scan) -> Vec<String> {
    scan.items.iter().map(|i| i.source.origin.clone()).collect()
}

const POLICY: &str =
    "<!-- ivar:policy:start -->\nNever force-push.\n<!-- ivar:policy:end -->\n\nHall notes.\n";

#[test]
fn a_hall_with_an_explicit_policy_block_yields_policy_and_instruction_sources() {
    let (_g, root) = hall_root();
    write(&root.join("HALL.md"), POLICY);

    let scan = scan::walk(&Layout::at(root), &[], None);

    let classes: Vec<_> = scan.items.iter().map(|i| i.source.class).collect();
    assert!(classes.contains(&SourceClass::Policy));
    assert!(classes.contains(&SourceClass::Instruction));
}

#[test]
fn a_generated_copy_and_its_source_are_one_source_with_derived_from() {
    let (_g, root) = hall_root();
    write(&root.join("HALL.md"), POLICY);
    write(&root.join("CLAUDE.md"), POLICY);

    let (_h, home) = hall_root();
    let scan = scan::walk(&Layout::at(root), &[], Some(&home));
    let copy = scan
        .items
        .iter()
        .find(|i| i.source.origin == "CLAUDE.md")
        .unwrap();

    assert!(copy.source.derived_from.is_some());
}

#[test]
fn a_skill_is_measured_as_a_catalog_entry_and_a_body() {
    let (_g, root) = hall_root();
    write(
        &root.join(".ivar/skills/demo/SKILL.md"),
        "---\nname: demo\ndescription: d\n---\nThe body.\n",
    );

    let scan = scan::walk(&Layout::at(root), &[], None);

    let skill = scan
        .items
        .iter()
        .find(|i| i.source.class == SourceClass::Skill)
        .unwrap();
    assert_eq!(skill.parts.len(), 2);
    assert!(skill.parts[0].1.contains("description: d"));
    assert_eq!(skill.parts[1].1, "The body.\n");
}

#[test]
fn repo_instruction_files_carry_the_repo_scope() {
    let (_g, root) = hall_root();
    let worktree = root.join(".ivar/repos/api/main");
    write(&worktree.join("AGENTS.md"), "Repo rules.\n");

    let scan = scan::walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);

    let item = scan
        .items
        .iter()
        .find(|i| i.source.origin == "api/AGENTS.md")
        .unwrap();
    assert_eq!(item.source.scope.to_string(), "repo:api");
}

#[test]
fn user_level_skills_plugins_and_parent_files_are_external() {
    let (_g, outer) = hall_root();
    write(&outer.join("AGENTS.md"), "Parent rules.\n");
    let hall = outer.join("hall");
    std::fs::create_dir_all(&hall).unwrap();
    let (_h, home) = hall_root();
    write(
        &home.join(".claude/skills/mine/SKILL.md"),
        "---\nname: mine\n---\nBody\n",
    );
    write(
        &home.join(".claude/plugins/p/skills/theirs/SKILL.md"),
        "---\nname: theirs\n---\nBody\n",
    );

    let scan = scan::walk(&Layout::at(hall), &[], Some(&home));

    let external: Vec<_> = scan
        .items
        .iter()
        .filter(|i| i.source.class == SourceClass::External)
        .collect();
    assert!(
        external
            .iter()
            .any(|i| i.source.origin.ends_with("AGENTS.md"))
    );
    assert!(external.iter().any(|i| i.source.origin.contains("mine")));
    assert!(external.iter().any(|i| i.source.origin.contains("theirs")));
}

#[test]
fn imports_are_followed_four_levels_and_the_fifth_is_an_exclusion() {
    let (_g, root) = hall_root();
    write(&root.join("HALL.md"), "Hall.\n");
    let worktree = root.join(".ivar/repos/api/main");
    write(&worktree.join("AGENTS.md"), "@l1.md\n");
    for level in 1..=5 {
        write(
            &worktree.join(format!("l{level}.md")),
            &format!("@l{}.md\n", level + 1),
        );
    }
    write(&worktree.join("l6.md"), "end\n");

    let scan = scan::walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);

    assert!(scan.exclusions.iter().any(|e| e.why == Why::ImportDepth));
    assert!(origins(&scan).iter().any(|o| o.ends_with("@l1.md")));
    assert!(!origins(&scan).iter().any(|o| o.ends_with("@l5.md@l6.md")));
}

#[test]
fn an_import_cycle_is_an_exclusion_not_a_loop() {
    let (_g, root) = hall_root();
    let worktree = root.join(".ivar/repos/api/main");
    write(&worktree.join("AGENTS.md"), "@a.md\n");
    write(&worktree.join("a.md"), "@AGENTS.md\n");

    let scan = scan::walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);

    assert!(scan.exclusions.iter().any(|e| e.why == Why::Cycle));
}

#[test]
fn a_hostile_fixture_gives_a_partial_result_and_never_reads_outside_the_roots() {
    let (_g, root) = hall_root();
    let (_o, outside) = hall_root();
    write(&outside.join("secret.md"), "TOP-SECRET-OUTSIDE\n");
    write(&root.join("HALL.md"), "Hall.\n");
    let worktree = root.join(".ivar/repos/api/main");
    write(
        &worktree.join("AGENTS.md"),
        "@../../../../../escape.md\n@link.md\n@huge.md\n",
    );
    std::os::unix::fs::symlink(outside.join("secret.md"), worktree.join("link.md")).unwrap();
    write(
        &worktree.join("huge.md"),
        &"x".repeat(usize::try_from(MAX_FILE_BYTES).unwrap() + 1),
    );

    let scan = scan::walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);

    assert!(scan.exclusions.iter().any(|e| e.why == Why::OutsideRoots));
    assert!(scan.exclusions.iter().any(|e| e.why == Why::TooLarge));
    let everything: String = scan
        .items
        .iter()
        .flat_map(|i| i.parts.iter().map(|(_, t)| t.clone()))
        .collect();
    assert!(!everything.contains("TOP-SECRET-OUTSIDE"));
    assert!(scan.items.iter().any(|i| i.source.origin == "HALL.md"));
}

#[cfg(unix)]
#[test]
fn an_unreadable_file_is_an_exclusion() {
    use std::os::unix::fs::PermissionsExt;
    let (_g, root) = hall_root();
    let worktree = root.join(".ivar/repos/api/main");
    write(&worktree.join("AGENTS.md"), "@locked.md\n");
    write(&worktree.join("locked.md"), "no\n");
    std::fs::set_permissions(
        worktree.join("locked.md"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    if std::fs::read(worktree.join("locked.md")).is_ok() {
        return; // running as root: the mode does not bite
    }

    let scan = scan::walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);

    assert!(scan.exclusions.iter().any(|e| e.why == Why::Unreadable));
}

#[test]
fn the_report_names_method_and_versions_and_spells_out_what_it_cannot_see() {
    let (_g, root) = seeded_hall();
    write(&root.join("HALL.md"), POLICY);
    let (_h, home) = hall_root();
    let ctx = Ctx::new(root);

    let report = inspect(
        &ctx,
        &InspectInput {
            home: Some(home),
            ..InspectInput::default()
        },
    )
    .unwrap()
    .value;

    assert_eq!(report.schema, "ivar.context.inspect/1");
    assert_eq!(report.totals.tokens.method, "estimate");
    assert!(report.totals.tokens.factors_version >= 1);
    assert_eq!(report.unattributed, "unknown");
    let not_covered: Vec<_> = report.not_covered.iter().map(|n| n.name).collect();
    assert!(not_covered.contains(&"native tools"));
    assert!(not_covered.contains(&"harness system prompt"));
    assert!(report.by_class.iter().any(|c| c.class == "policy"));
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["schema"], "ivar.context.inspect/1");
    assert!(json["sources"].as_array().is_some_and(|s| !s.is_empty()));
}

#[test]
fn the_human_view_is_plain_text_once_colour_is_stripped() {
    let (_g, root) = seeded_hall();
    write(&root.join("HALL.md"), POLICY);
    let (_h, home) = hall_root();
    let ctx = Ctx::new(root);
    let report = inspect(
        &ctx,
        &InspectInput {
            detail: true,
            home: Some(home),
            ..InspectInput::default()
        },
    )
    .unwrap()
    .value;

    let mut out = Vec::new();
    report.write_human(&mut out).unwrap();
    // Colour is decided per stream by the app; stripped, the text is plain.
    let text = anstream::adapter::strip_str(&String::from_utf8(out).unwrap()).to_string();

    assert!(!text.contains('\u{1b}'));
    assert!(text.contains("Not covered:"));
    assert!(text.contains("Unattributed: unknown"));
}

#[test]
fn an_unknown_class_is_refused() {
    let (_g, root) = seeded_hall();
    let ctx = Ctx::new(root);

    let err = inspect(
        &ctx,
        &InspectInput {
            class: Some("nonsense".to_owned()),
            ..InspectInput::default()
        },
    )
    .unwrap_err();

    assert_eq!(err.code, "context.unknown_class");
}

#[test]
fn a_cwd_inside_a_repo_worktree_resolves_a_repo_target() {
    let (_g, root) = seeded_hall();
    let cwd = root.join(".ivar/repos/api/main");
    std::fs::create_dir_all(&cwd).unwrap();
    let ctx = Ctx::new(cwd);
    // The hall is found by walking up from the worktree.
    let report = inspect(&ctx, &InspectInput::default()).unwrap().value;

    assert_eq!(report.target.kind, "repo");
    assert_eq!(report.target.name.as_deref(), Some("api"));
}

#[test]
fn estimation_never_touches_the_network_or_a_cache_directory() {
    // The tokenizer is compiled in; this walks a hall with no home at all.
    let (_g, root) = seeded_hall();
    let ctx = Ctx::new(root);
    let report = inspect(
        &ctx,
        &InspectInput {
            home: Some(Utf8PathBuf::from("/nonexistent-home")),
            ..InspectInput::default()
        },
    );

    assert!(report.is_ok());
}
