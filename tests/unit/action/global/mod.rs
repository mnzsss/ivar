#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::mpsc;
use std::time::Duration;

use super::*;
use crate::domain::provider::Provider;
use crate::test_support::canonical_temp_dir;

fn ctx(home: &camino::Utf8Path) -> Ctx {
    Ctx::new(home.to_owned()).with_home(Some(home.to_owned()))
}

#[test]
fn reading_creates_nothing_and_answers_with_the_defaults() {
    let (_guard, home) = canonical_temp_dir();

    let global = Global::read(&ctx(&home)).unwrap();

    assert_eq!(global.config, GlobalConfig::default());
    assert!(global.skills().unwrap().skills.is_empty());
    assert!(!home.join(".ivar").exists());
}

#[test]
fn the_first_change_sets_everything_up_and_a_later_one_keeps_it() {
    let (_guard, home) = canonical_temp_dir();
    let first = Global::write(&ctx(&home)).unwrap();
    assert!(first.layout.skills().is_dir());
    assert!(first.layout.config().is_file());
    let mut chosen = first.config.clone();
    chosen.providers = std::collections::BTreeSet::from([Provider::Codex]);
    store::write_config(&first.layout, &chosen).unwrap();
    drop(first);

    let second = Global::write(&ctx(&home)).unwrap();

    assert_eq!(second.config, chosen);
}

#[test]
fn what_an_interrupted_command_was_putting_together_is_thrown_away() {
    let (_guard, home) = canonical_temp_dir();
    let layout = GlobalLayout::at(&home);
    fs::ensure_dir(&layout.staging().join("half")).unwrap();
    fs::write_text(&layout.staging().join("half/SKILL.md"), "x").unwrap();

    let _global = Global::write(&ctx(&home)).unwrap();

    assert!(fs::read_dir(&layout.staging()).unwrap().is_empty());
}

#[test]
fn two_commands_never_change_the_skills_at_once() {
    let (_guard, home) = canonical_temp_dir();
    let first = Global::write(&ctx(&home)).unwrap();
    let (opened, done) = mpsc::channel();
    let other = ctx(&home);
    let waiter = std::thread::spawn(move || {
        let _second = Global::write(&other).unwrap();
        opened.send(()).unwrap();
    });

    assert!(done.recv_timeout(Duration::from_millis(300)).is_err());
    drop(first);
    done.recv_timeout(Duration::from_secs(10)).unwrap();
    waiter.join().unwrap();
}

#[test]
fn without_a_home_directory_the_command_is_refused() {
    let ctx = Ctx::new("/somewhere").with_home(None);

    assert_eq!(Global::read(&ctx).unwrap_err().code, "skill.global.no_home");
    assert_eq!(
        Global::write(&ctx).unwrap_err().code,
        "skill.global.no_home"
    );
}

#[test]
fn a_command_can_be_run_whatever_the_skill_is_called() {
    for (id, written) in [
        ("v2.lint_a-b", "v2.lint_a-b"),
        ("$(id)", "'$(id)'"),
        ("-x", "-- -x"),
    ] {
        assert_eq!(
            command("enable", id),
            format!("ivar skill enable -g {written}")
        );
    }
}
