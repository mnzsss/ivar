#![allow(clippy::expect_used, clippy::unwrap_used)]

use crate::action::Ctx;
use crate::action::global::fixture::{Machine, from};
use crate::action::global::{global_command, hall_to_change, shows_global};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::test_support::canonical_temp_dir;

#[test]
fn reads_default_to_global_only_outside_a_hall_with_a_home() {
    let machine = Machine::new();
    assert!(shows_global(&machine.ctx, false));
    let without_home = Ctx::new(machine.home.clone());
    assert!(!shows_global(&without_home, false));
    assert!(shows_global(&without_home, true));
}

#[test]
fn change_outside_a_hall_offers_global_scope_only_with_a_home() {
    let machine = Machine::new();
    let failure = hall_to_change(&machine.ctx, "remove").unwrap_err();
    assert_eq!(failure.code, "hall.not_found");
    assert_eq!(failure.fix_actions.len(), 2);
    assert!(
        failure
            .fix_actions
            .get(1)
            .is_some_and(|action| action.what.contains("--global"))
    );

    let (_guard, cwd) = canonical_temp_dir();
    let without_home = Ctx::new(cwd);
    let failure = hall_to_change(&without_home, "remove").unwrap_err();
    assert_eq!(failure.code, "hall.not_found");
    assert_eq!(failure.fix_actions.len(), 1);
}

#[test]
fn global_commands_quote_names_and_mark_removal_as_unsafe() {
    assert_eq!(
        super::super::command("remove", "my notes"),
        "ivar skill remove -g 'my notes'"
    );
    assert!(!super::global_fix("remove", "ivar skill remove -g notes".to_owned()).safe);
    assert!(super::global_fix("disable", "ivar skill disable -g notes".to_owned()).safe);
}

#[test]
fn a_skill_kept_with_changes_comes_only_with_the_commands_that_take_it() {
    let machine = Machine::new();
    crate::action::global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    machine.edit("lint", "rules.md", "edited");
    fs::remove_path(&machine.layout().skill("lint")).unwrap();

    for verb in ["detach", "enable", "disable"] {
        assert_eq!(
            global_command(&machine.ctx, verb, "lint"),
            Some(format!("ivar skill {verb} -g lint"))
        );
    }
    for verb in ["remove", "update"] {
        assert_eq!(global_command(&machine.ctx, verb, "lint"), None);
    }
}

#[test]
fn a_name_nobody_has_is_answered_as_before() {
    let machine = Machine::new();
    let (_hall, ctx) = machine.hall();
    let layout = Layout::at(ctx.cwd.clone());
    fs::ensure_dir(&machine.layout().settings()).unwrap();
    fs::write_text(&machine.layout().config(), "{").unwrap();

    for ctx in [Ctx::new(ctx.cwd.clone()), ctx] {
        let failure = crate::action::skill::remove::remove(
            &ctx,
            &crate::action::skill::remove::RemoveInput {
                skill: "nobody".to_owned(),
            },
        )
        .unwrap_err();

        assert_eq!(failure.code, "skill.not_found");
        assert_eq!(
            failure.actual,
            Some(format!(
                "no directory at `{}` or `{}`",
                layout.hall_skills_local().join("nobody"),
                layout.hall_skills().join("nobody")
            ))
        );
        assert_eq!(
            failure
                .fix_actions
                .iter()
                .map(|fix| fix.code)
                .collect::<Vec<_>>(),
            ["skill.list"]
        );
    }
}

#[test]
fn a_global_skill_with_a_broken_header_is_suggested_too() {
    let machine = Machine::new();
    let (_hall, ctx) = machine.hall();
    fs::ensure_dir(&machine.layout().skill("broken")).unwrap();
    fs::write_text(&machine.layout().skill("broken/SKILL.md"), "no header").unwrap();

    let failure = crate::action::skill::remove::remove(
        &ctx,
        &crate::action::skill::remove::RemoveInput {
            skill: "broken".to_owned(),
        },
    )
    .unwrap_err();

    let commands: Vec<_> = failure
        .fix_actions
        .iter()
        .filter_map(|fix| fix.command.as_deref())
        .collect();
    assert!(
        commands.contains(&"ivar skill remove -g broken"),
        "{commands:?}"
    );
}
