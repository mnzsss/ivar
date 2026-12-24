#![allow(clippy::expect_used, clippy::unwrap_used)]

use crate::action::Ctx;
use crate::action::global::fixture::{Machine, OLD, bare, from};
use crate::action::skill::create::CreateInput;
use crate::action::skill::doctor::doctor;
use crate::domain::finding::Severity;
use crate::error::WriteHuman;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::test_support::{canonical_temp_dir, seeded_hall};

#[test]
fn a_hall_has_its_own_problems_and_the_global_ones_apart() {
    let (_hall_guard, root) = seeded_hall();
    let (_home_guard, home) = canonical_temp_dir();
    let ctx = Ctx::new(root.clone()).with_home(Some(home));
    let skills = Layout::at(root).hall_skills();
    fs::ensure_dir(&skills.join("broken")).unwrap();
    fs::ensure_dir(&skills.join("audit")).unwrap();
    fs::write_text(
        &skills.join("audit/SKILL.md"),
        "---\nname: audit\ndescription: Use it.\n---\n\nBody.\n",
    )
    .unwrap();
    crate::action::global::create(
        &ctx,
        &CreateInput {
            id: "audit".to_owned(),
            description: "Use it.".to_owned(),
            hall: false,
        },
    )
    .unwrap();

    let outcome = doctor(&ctx).unwrap().value;

    assert_eq!(outcome.count, 1);
    let codes = |found: &[crate::domain::finding::Finding]| {
        found.iter().map(|f| f.code).collect::<Vec<_>>()
    };
    assert_eq!(codes(&outcome.problems), ["skill.unreadable"]);
    assert_eq!(
        codes(outcome.global.as_deref().unwrap()),
        ["skill.duplicate_name"]
    );
    let mut text = Vec::new();
    outcome.write_human(&mut text).unwrap();
    let text = String::from_utf8(text).unwrap();
    assert!(text.contains("2 problems found:"), "{text}");
    assert!(text.contains("  1. "), "{text}");
    assert!(text.contains("  2. "), "{text}");
}

fn add(machine: &Machine, path: &str) {
    crate::action::global::add(&machine.ctx, &from("owner/toolkit", Some(path))).unwrap();
}

#[test]
fn a_machine_in_order_has_nothing_to_settle() {
    let machine = Machine::new();
    machine.author("mine");
    add(&machine, "skills/lint");

    let outcome = crate::action::global::doctor(&machine.ctx).unwrap().value;

    assert_eq!(outcome.problems, []);
    assert_eq!(outcome.count, 0);
}

#[test]
fn everything_between_an_agent_and_a_skill_is_found() {
    let machine = Machine::new();
    let layout = machine.layout();
    fs::ensure_dir(&machine.installed("taken")).unwrap();
    machine.author("taken");
    machine.author("unlinked");
    add(&machine, "skills/lint");
    add(&machine, "skills/fmt");
    fs::ensure_dir(&layout.skill("broken")).unwrap();
    machine.edit("lint", "rules.md", "edited");
    fs::remove_path(&layout.download("fmt", OLD)).unwrap();
    fs::ensure_dir(&layout.skill("loose")).unwrap();
    fs::write_text(
        &layout.skill("loose").join("SKILL.md"),
        "---\nname: loose\nsource:\n  repo: owner/toolkit\n  path: skills/lint\n  ref: HEAD\n---\n",
    )
    .unwrap();
    fs::remove_file(&machine.installed("unlinked")).unwrap();

    let outcome = crate::action::global::doctor(&machine.ctx).unwrap().value;

    assert_eq!(
        outcome.problems.iter().map(|p| p.code).collect::<Vec<_>>(),
        [
            "skill.unreadable",
            "skill.global.changed",
            "skill.global.not_downloaded",
            "skill.global.unpinned",
            "skill.global.name_taken",
            "skill.global.link_stale",
        ]
    );
    assert_eq!(outcome.count, 6);
}

/// Make the pointer of `lint` name another folder of the same commit.
fn move_pointer(machine: &Machine) {
    let pointer = machine.layout().skill("lint").join("SKILL.md");
    let text = fs::read_text(&pointer).unwrap().unwrap();
    fs::write_text(&pointer, &text.replace("skills/lint", "skills/fmt")).unwrap();
}

#[test]
fn a_pointer_that_moved_to_another_folder_has_no_content_here() {
    let machine = Machine::new();
    add(&machine, "skills/lint");
    move_pointer(&machine);

    let outcome = crate::action::global::doctor(&machine.ctx).unwrap().value;

    assert_eq!(
        outcome.problems.iter().map(|p| p.code).collect::<Vec<_>>(),
        ["skill.global.not_downloaded"]
    );
}

#[test]
fn an_agent_chosen_later_does_not_get_the_folder_a_pointer_left() {
    let machine = Machine::new();
    add(&machine, "skills/lint");
    move_pointer(&machine);

    crate::action::global::initialize(
        &machine.ctx,
        &crate::action::global::GlobalInitInput {
            providers: vec!["claude-code".to_owned(), "codex".to_owned()],
            ..Default::default()
        },
    )
    .unwrap();

    assert!(machine.reads("lint").is_some());
    let other = machine.home.join(".agents/skills/lint");
    assert_eq!(fs::read_symlink(&other).unwrap(), fs::SymlinkTarget::Absent);
}

#[test]
fn what_would_stop_the_next_sync_is_a_problem() {
    let (_guard, root) = canonical_temp_dir();
    let machine = Machine::new();
    machine.link(&bare(&root));
    machine.author("notes");
    crate::action::global::sync(&machine.ctx).unwrap();
    let tool = machine.layout().skill("notes/tool");
    fs::ensure_dir(&tool).unwrap();
    crate::test_support::git(&tool, &["init", "--quiet"]);
    fs::write_text(&tool.join("run.sh"), "echo").unwrap();

    assert_told_as_sync_refuses(&machine, "skill.global.nested_repository");

    fs::remove_path(&tool).unwrap();
    machine.repo_git(&["checkout", "--quiet", "--detach"]);

    assert_told_as_sync_refuses(&machine, "skill.global.repository_busy");
}

/// The only problem is the refusal of the next sync, in its own words.
fn assert_told_as_sync_refuses(machine: &Machine, code: &str) {
    let head = machine.head();
    let problems = crate::action::global::doctor(&machine.ctx)
        .unwrap()
        .value
        .problems;
    assert_eq!(machine.head(), head);
    let refusal = crate::action::global::sync(&machine.ctx).unwrap_err();
    assert_eq!(refusal.code, code);
    let told = problems
        .iter()
        .map(|p| {
            (
                p.code,
                p.severity,
                p.subject.as_str(),
                p.message.as_str(),
                p.fix.action.as_str(),
            )
        })
        .collect::<Vec<_>>();
    let fix = refusal.fix_actions.first().unwrap();
    assert_eq!(
        told,
        [(
            refusal.code,
            Severity::Warning,
            "skills",
            refusal.what.as_str(),
            fix.what.as_str(),
        )]
    );
}
