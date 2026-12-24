#![allow(clippy::expect_used, clippy::unwrap_used)]

use crate::action::Ctx;
use crate::action::global::fixture::{Machine, OLD, from};
use crate::action::skill::create::CreateInput;
use crate::action::skill::doctor::doctor;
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
