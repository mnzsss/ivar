#![allow(clippy::expect_used, clippy::unwrap_used)]

use crate::action::Ctx;
use crate::action::global::fixture::Machine;
use crate::action::global::{hall_to_change, shows_global};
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
