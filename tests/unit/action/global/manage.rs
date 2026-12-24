#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeSet;

use camino::Utf8Path;

use super::*;
use crate::action::global::{GlobalInitInput, initialize};
use crate::domain::provider::Provider;
use crate::error::WriteHuman;
use crate::test_support::canonical_temp_dir;

fn ctx(home: &Utf8Path) -> Ctx {
    Ctx::new(home.to_owned()).with_home(Some(home.to_owned()))
}

fn new(id: &str, hall: bool) -> CreateInput {
    CreateInput {
        id: id.to_owned(),
        description: "Use it.".to_owned(),
        hall,
    }
}

fn named(id: &str) -> ToggleInput {
    ToggleInput {
        skill: id.to_owned(),
    }
}

fn codes<T>(report: &crate::error::Report<T>) -> Vec<&'static str> {
    report.warnings.iter().map(|w| w.code).collect()
}

fn text(change: &GlobalChange) -> String {
    let mut out = Vec::new();
    change.write_human(&mut out).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn an_interrupted_global_removal_finishes_from_its_staged_pointer() {
    let machine = crate::action::global::fixture::Machine::new();
    crate::action::global::add(
        &machine.ctx,
        &crate::action::global::fixture::from("owner/toolkit", Some("skills/lint")),
    )
    .unwrap();
    let layout = machine.layout();
    crate::infra::fs::ensure_dir(&layout.staging()).unwrap();
    crate::infra::fs::rename(
        &layout.skill("lint"),
        &layout.staging().join("removed-lint"),
    )
    .unwrap();

    remove(
        &machine.ctx,
        &RemoveInput {
            skill: "lint".to_owned(),
        },
    )
    .unwrap();

    assert!(machine.reads("lint").is_none());
    assert!(
        crate::infra::fs::read_dir(&layout.all_downloads())
            .unwrap_or_default()
            .is_empty()
    );
    assert_eq!(
        remove(
            &machine.ctx,
            &RemoveInput {
                skill: "lint".to_owned()
            }
        )
        .unwrap_err()
        .code,
        "skill.not_found"
    );
}

fn link_origin(ctx: &Ctx) {
    let input = GlobalInitInput {
        origin: Some("backup.git".to_owned()),
        ..GlobalInitInput::default()
    };
    initialize(ctx, &input).unwrap();
}

#[test]
fn a_created_skill_is_in_the_repository_and_in_the_agent_at_once() {
    let (_guard, home) = canonical_temp_dir();
    let input = CreateInput {
        description: "Use when: writing: things".to_owned(),
        ..new("notes", false)
    };

    let report = create(&ctx(&home), &input).unwrap();

    assert_eq!(report.value.change, Change::Created);
    let global = Global::read(&ctx(&home)).unwrap();
    let own = fs::read_text(&global.layout.skill("notes").join("SKILL.md"))
        .unwrap()
        .unwrap();
    let seen = fs::read_text(&home.join(".claude/skills/notes/SKILL.md"))
        .unwrap()
        .unwrap();
    assert_eq!(own, seen);
    let skills = global.skills().unwrap();
    let skill = skills.get("notes").unwrap();
    assert_eq!(
        skill.description.as_deref(),
        Some("Use when: writing: things")
    );
    assert!(
        text(&report.value).contains("Created global skill `notes` at "),
        "{}",
        text(&report.value)
    );
}

#[test]
fn a_name_that_is_taken_or_cannot_be_a_folder_is_refused() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = ctx(&home);
    create(&ctx, &new("notes", false)).unwrap();
    let file = home.join(".ivar/global/repo/skills/notes/SKILL.md");
    let before = fs::read_text(&file).unwrap();

    let again = create(&ctx, &new("notes", false)).unwrap_err();
    assert_eq!(again.code, "skill.already_exists");
    assert_eq!(fs::read_text(&file).unwrap(), before);

    let fresh = canonical_temp_dir();
    for input in [new("../notes", false), new("notes", true)] {
        create(
            &super::super::Ctx::new(fresh.1.clone()).with_home(Some(fresh.1.clone())),
            &input,
        )
        .unwrap_err();
        assert!(!fresh.1.join(".ivar").exists());
    }
    let hall = create(&self::ctx(&fresh.1), &new("notes", true)).unwrap_err();
    assert_eq!(hall.code, "skill.global.hall_option");
}

#[test]
fn a_link_with_the_name_is_taken_too() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = ctx(&home);
    let global = Global::write(&ctx).unwrap();
    let link = global.layout.skill("notes");
    fs::create_symlink(&home.join("nowhere"), &link).unwrap();
    drop(global);

    let error = create(&ctx, &new("notes", false)).unwrap_err();

    assert_eq!(error.code, "skill.already_exists");
    assert_eq!(
        fs::read_symlink(&link).unwrap(),
        fs::SymlinkTarget::Target(home.join("nowhere"))
    );
}

#[test]
fn a_skills_folder_that_is_a_link_is_refused_and_not_written_to() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = ctx(&home);
    let global = Global::write(&ctx).unwrap();
    let skills = global.layout.skills();
    drop(global);
    fs::remove_path(&skills).unwrap();
    fs::ensure_dir(&home.join("other")).unwrap();
    fs::create_symlink(&home.join("other"), &skills).unwrap();

    let error = create(&ctx, &new("notes", false)).unwrap_err();

    assert_eq!(error.code, "skill.global.not_a_folder");
    assert!(fs::read_dir(&home.join("other")).unwrap().is_empty());
}

#[test]
fn a_disabled_skill_leaves_the_agent_until_it_is_enabled() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = ctx(&home);
    create(&ctx, &new("notes", false)).unwrap();
    let agent = home.join(".claude/skills/notes");
    let folder = home.join(".ivar/global/repo/skills/notes/SKILL.md");
    let own = fs::read_text(&folder).unwrap();

    let off = disable(&ctx, &named("notes")).unwrap();
    assert_eq!(off.value.change, Change::Disabled);
    assert_eq!(off.value.skills.len(), 1);
    assert!(!off.value.unsent);
    assert!(!agent.exists());
    assert_eq!(fs::read_text(&folder).unwrap(), own);

    let again = disable(&ctx, &named("notes")).unwrap();
    assert!(again.value.skills.is_empty());
    assert_eq!(again.value.unchanged, ["notes"]);
    assert!(text(&again.value).contains("is already disabled."));

    enable(&ctx, &named("notes")).unwrap();
    assert!(agent.join("SKILL.md").is_file());
    let on = enable(&ctx, &named("notes")).unwrap();
    assert_eq!(on.value.unchanged, ["notes"]);
}

#[test]
fn repeating_finishes_what_an_interruption_left() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = ctx(&home);
    create(&ctx, &new("notes", false)).unwrap();
    disable(&ctx, &named("notes")).unwrap();
    let agent = home.join(".claude/skills/notes");
    let target = home.join(".ivar/global/repo/skills/notes");
    fs::create_symlink(&target, &agent).unwrap();

    let report = disable(&ctx, &named("notes")).unwrap();

    assert_eq!(report.value.unchanged, ["notes"]);
    assert!(!agent.exists());
}

#[test]
fn a_new_skill_starts_enabled_whatever_was_chosen_for_an_older_one() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = ctx(&home);
    create(&ctx, &new("notes", false)).unwrap();
    disable(&ctx, &named("notes")).unwrap();
    fs::remove_path(&home.join(".ivar/global/repo/skills/notes")).unwrap();

    create(&ctx, &new("notes", false)).unwrap();

    assert!(home.join(".claude/skills/notes/SKILL.md").is_file());
    assert!(Global::read(&ctx).unwrap().config.disabled.is_empty());
}

#[test]
fn a_name_no_global_skill_has_is_refused() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = ctx(&home);
    create(&ctx, &new("notes", false)).unwrap();
    for name in ["nobody", "../../etc"] {
        for run in [enable, disable] {
            let error = run(&ctx, &named(name)).unwrap_err();
            assert_eq!(error.code, "skill.not_found");
        }
    }
    disable(&ctx, &named("notes")).unwrap();
    fs::remove_path(&home.join(".ivar/global/repo/skills/notes")).unwrap();

    let first = enable(&ctx, &named("notes")).unwrap();
    assert_eq!(first.value.skills.len(), 1);
    let second = enable(&ctx, &named("notes")).unwrap_err();
    assert_eq!(second.code, "skill.not_found");
    assert_eq!(
        disable(&ctx, &named("notes")).unwrap_err().code,
        "skill.not_found"
    );
}

#[test]
fn a_skill_that_cannot_be_read_is_enabled_with_a_warning() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = ctx(&home);
    create(&ctx, &new("notes", false)).unwrap();
    disable(&ctx, &named("notes")).unwrap();
    let file = home.join(".ivar/global/repo/skills/notes/SKILL.md");
    fs::write_text(&file, "---\nname: notes\ndescription: Use when: x\n---\n").unwrap();

    let report = enable(&ctx, &named("notes")).unwrap();

    assert_eq!(codes(&report), ["skill.unreadable"]);
    assert!(Global::read(&ctx).unwrap().config.disabled.is_empty());
    assert!(!home.join(".claude/skills/notes").exists());
}

#[test]
fn a_name_taken_in_the_agent_is_told_every_time() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = ctx(&home);
    let theirs = home.join(".claude/skills/notes");
    fs::ensure_dir(&theirs).unwrap();
    fs::write_text(&theirs.join("SKILL.md"), "mine").unwrap();

    let made = create(&ctx, &new("notes", false)).unwrap();
    assert_eq!(codes(&made), ["skill.global.name_taken"]);
    let again = enable(&ctx, &named("notes")).unwrap();
    assert_eq!(codes(&again), ["skill.global.name_taken"]);

    assert_eq!(
        fs::read_text(&theirs.join("SKILL.md")).unwrap().unwrap(),
        "mine"
    );
}

#[test]
fn a_problem_of_another_skill_is_not_told() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = ctx(&home);
    fs::ensure_dir(&home.join(".claude/skills/notes")).unwrap();
    create(&ctx, &new("notes", false)).unwrap();

    let other = create(&ctx, &new("other", false)).unwrap();

    assert!(other.warnings.is_empty());
}

#[test]
fn only_a_change_to_the_repository_asks_for_a_sync() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = ctx(&home);
    let alone = create(&ctx, &new("notes", false)).unwrap();
    assert!(!alone.value.unsent);
    assert!(!text(&alone.value).contains("sync"));

    link_origin(&ctx);
    let made = create(&ctx, &new("other", false)).unwrap();
    assert!(made.value.unsent);
    assert!(text(&made.value).contains("ivar skill sync -g"));
    let off = disable(&ctx, &named("other")).unwrap();
    assert!(!off.value.unsent);
    assert!(!text(&off.value).contains("sync"));
}

#[test]
fn a_broken_repository_does_not_undo_a_change() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = ctx(&home);
    link_origin(&ctx);
    let config = home.join(".ivar/global/repo/.git/config");
    let broken = format!("{}\n[broken\n", fs::read_text(&config).unwrap().unwrap());
    fs::write_text(&config, &broken).unwrap();

    let report = create(&ctx, &new("notes", false)).unwrap();

    assert!(report.value.unsent);
    assert!(home.join(".claude/skills/notes/SKILL.md").is_file());
    assert_eq!(
        report.value.providers,
        BTreeSet::from([Provider::ClaudeCode])
    );
}

#[test]
fn a_skill_made_again_after_an_interrupted_removal_is_removed() {
    let machine = crate::action::global::fixture::Machine::new();
    create(&machine.ctx, &new("notes", false)).unwrap();
    let layout = machine.layout();
    let left = layout.staging().join("removed-notes");
    crate::infra::fs::ensure_dir(&left).unwrap();
    crate::infra::fs::write_text(&left.join("SKILL.md"), "old").unwrap();

    remove(
        &machine.ctx,
        &RemoveInput {
            skill: "notes".to_owned(),
        },
    )
    .unwrap();

    assert!(machine.reads("notes").is_none());
    assert!(machine.keeps("notes").is_none());
    assert!(
        crate::infra::fs::read_dir(&layout.staging())
            .unwrap_or_default()
            .is_empty()
    );
}

fn without_a_pointer() -> crate::action::global::fixture::Machine {
    let machine = crate::action::global::fixture::Machine::new();
    crate::action::global::add(
        &machine.ctx,
        &crate::action::global::fixture::from("owner/toolkit", Some("skills/lint")),
    )
    .unwrap();
    fs::remove_path(&machine.layout().skill("lint")).unwrap();
    machine
}

fn removal(id: &str) -> RemoveInput {
    RemoveInput {
        skill: id.to_owned(),
    }
}

#[test]
fn a_removed_skill_leaves_the_repository_the_agent_and_no_choice_behind() {
    let machine = crate::action::global::fixture::Machine::new();
    machine.author("notes");
    disable(&machine.ctx, &named("notes")).unwrap();

    remove(&machine.ctx, &removal("notes")).unwrap();

    assert!(machine.keeps("notes").is_none());
    assert_eq!(
        fs::read_symlink(&machine.installed("notes")).unwrap(),
        fs::SymlinkTarget::Absent
    );
    assert!(
        Global::read(&machine.ctx)
            .unwrap()
            .config
            .disabled
            .is_empty()
    );

    machine.author("notes");
    assert!(machine.reads("notes").is_some());
}

#[test]
fn a_removal_that_was_interrupted_is_finished() {
    let machine = without_a_pointer();

    remove(&machine.ctx, &removal("lint")).unwrap();

    assert_eq!(
        fs::read_symlink(&machine.installed("lint")).unwrap(),
        fs::SymlinkTarget::Absent
    );
    assert!(
        !machine
            .layout()
            .download("lint", crate::action::global::fixture::OLD)
            .exists()
    );
    let again = remove(&machine.ctx, &removal("lint")).unwrap_err();
    assert_eq!(again.code, "skill.not_found");
}

#[test]
fn changes_kept_without_a_pointer_are_not_removed() {
    let machine = without_a_pointer();
    machine.edit("lint", "rules.md", "edited");

    let error = remove(&machine.ctx, &removal("lint")).unwrap_err();

    assert_eq!(error.code, "skill.global.changed");
    assert!(machine.reads("lint").is_some());
    assert_eq!(
        fs::read_text(&machine.installed("lint").join("rules.md"))
            .unwrap()
            .as_deref(),
        Some("edited")
    );
}

#[test]
fn a_skill_kept_with_changes_can_be_turned_off_and_on() {
    let machine = without_a_pointer();
    machine.edit("lint", "rules.md", "edited");

    disable(&machine.ctx, &named("lint")).unwrap();
    assert_eq!(
        fs::read_symlink(&machine.installed("lint")).unwrap(),
        fs::SymlinkTarget::Absent
    );

    enable(&machine.ctx, &named("lint")).unwrap();
    assert!(machine.reads("lint").is_some());
    assert!(
        Global::read(&machine.ctx)
            .unwrap()
            .config
            .disabled
            .is_empty()
    );
}

#[test]
fn only_the_exact_name_of_a_skill_is_acted_on() {
    let machine = crate::action::global::fixture::Machine::new();
    machine.author("notes");
    let config = machine.layout().config();
    let before = fs::read_text(&config).unwrap();

    for name in ["Notes", "..", "../../config.json", "notes/SKILL.md", ""] {
        for run in [enable, disable] {
            let error = run(&machine.ctx, &named(name)).unwrap_err();
            assert_eq!(error.code, "skill.not_found", "`{name}`");
        }
        let error = remove(&machine.ctx, &removal(name)).unwrap_err();
        assert_eq!(error.code, "skill.not_found", "`{name}`");
        assert_eq!(fs::read_text(&config).unwrap(), before, "`{name}`");
        assert!(machine.reads("notes").is_some(), "`{name}`");
    }
}

#[test]
fn a_name_nobody_has_is_not_removed_when_an_agents_folder_cannot_be_read() {
    let machine = crate::action::global::fixture::Machine::new();
    fs::write_text(&machine.home.join(".agents"), "a file").unwrap();

    let error = remove(&machine.ctx, &removal("nobody")).unwrap_err();

    assert_eq!(error.code, "skill.not_found");
}

#[test]
fn enabling_a_skill_whose_content_is_not_here_says_so() {
    let machine = crate::action::global::fixture::Machine::new();
    crate::action::global::add(
        &machine.ctx,
        &crate::action::global::fixture::from("owner/toolkit", Some("skills/lint")),
    )
    .unwrap();
    disable(&machine.ctx, &named("lint")).unwrap();
    fs::remove_path(&machine.layout().all_downloads()).unwrap();

    let report = enable(&machine.ctx, &named("lint")).unwrap();

    assert_eq!(codes(&report), ["skill.global.not_downloaded"]);
    assert!(
        Global::read(&machine.ctx)
            .unwrap()
            .config
            .disabled
            .is_empty()
    );
}

#[test]
fn enabling_a_skill_that_names_no_version_says_it_is_unpinned() {
    for sha in ["", "sha: main"] {
        let machine = crate::action::global::fixture::Machine::new();
        crate::action::global::add(
            &machine.ctx,
            &crate::action::global::fixture::from("owner/toolkit", Some("skills/lint")),
        )
        .unwrap();
        disable(&machine.ctx, &named("lint")).unwrap();
        let file = machine.layout().skill("lint").join("SKILL.md");
        let text = fs::read_text(&file).unwrap().unwrap();
        let text: Vec<&str> = text
            .lines()
            .map(|line| match line.trim_start().strip_prefix("sha:") {
                Some(_) if sha.is_empty() => "",
                Some(_) => "  sha: main",
                None => line,
            })
            .collect();
        fs::write_text(&file, &text.join("\n")).unwrap();

        let report = enable(&machine.ctx, &named("lint")).unwrap();

        assert_eq!(codes(&report), ["skill.global.unpinned"], "`{sha}`");
    }
}
