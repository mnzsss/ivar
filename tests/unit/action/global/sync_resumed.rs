#![allow(clippy::unwrap_used, clippy::expect_used)]

//! A sync that was stopped, or that meets what one left.

use super::*;
use crate::action::global::fixture::{Machine, OLD, from};
use crate::action::global::fixture::{Pair, moves, pair, run};
use crate::action::global::receive::clean_folder;
use crate::action::skill::toggle::ToggleInput;
use crate::infra::fs;
use crate::test_support::{canonical_temp_dir, write_executable};

fn disable(machine: &Machine, id: &str) {
    let input = ToggleInput {
        skill: id.to_owned(),
    };
    crate::action::global::disable(&machine.ctx, &input).unwrap();
}

fn remove(machine: &Machine, id: &str) {
    let input = crate::action::skill::remove::RemoveInput {
        skill: id.to_owned(),
    };
    crate::action::global::remove(&machine.ctx, &input).unwrap();
}

/// Both have `old`; the first then removes it and sends that.
fn removed_there() -> Pair {
    let p = pair();
    p.a.write("old", "one");
    p.a.write("notes", "one");
    run(&p.a);
    run(&p.b);
    fs::remove_path(&p.a.layout().skill("old")).unwrap();
    p
}

fn leave_cache(machine: &Machine) {
    fs::ensure_dir(&machine.layout().skill("old/__pycache__")).unwrap();
}

#[test]
fn a_sync_cut_after_the_move_is_finished_by_the_next_one() {
    let p = removed_there();
    disable(&p.b, "old");
    p.a.write("notes", "two");
    p.a.write("new", "one");
    run(&p.a);
    leave_cache(&p.b);
    p.b.repo_git(&["fetch", "--quiet", "origin"]);
    p.b.repo_git(&["merge", "--quiet", "--ff-only", "origin/main"]);

    let result = sync(&p.b.ctx).unwrap();

    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    assert!(!fs::exists(&p.b.layout().skill("old")).unwrap());
    assert!(Global::read(&p.b.ctx).unwrap().config.disabled.is_empty());
    assert!(p.b.reads("notes").unwrap().contains("two"));
    assert!(p.b.reads("new").is_some());
}

#[test]
fn a_sync_cut_in_the_middle_of_the_move_ends_like_the_other_machine() {
    let p = pair();
    for id in ["notes", "audit", "gone"] {
        p.a.write(id, "one");
    }
    run(&p.a);
    run(&p.b);
    p.a.write("notes", "two");
    p.a.write("audit", "two");
    fs::remove_path(&p.a.layout().skill("gone")).unwrap();
    run(&p.a);
    p.b.write("notes", "two");
    fs::remove_path(&p.b.layout().skill("gone/SKILL.md")).unwrap();

    let result = sync(&p.b.ctx).unwrap();

    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    assert!(!fs::exists(&p.b.layout().skill("gone")).unwrap());
    for id in ["notes", "audit"] {
        assert_eq!(p.b.reads(id), p.a.keeps(id), "{id}");
    }
}

#[test]
fn a_push_that_fails_leaves_everything_else_done() {
    let p = removed_there();
    run(&p.a);
    leave_cache(&p.b);
    p.b.write("audit", "one");
    let hook = p.remote.join("hooks/pre-receive");
    write_executable(&hook, "#!/bin/sh\necho 'not today' >&2\nexit 1\n");

    let failure = sync(&p.b.ctx).unwrap_err();

    let text = serde_json::to_string(&failure).unwrap();
    assert!(text.contains("not today"), "{text}");
    assert!(!fs::exists(&p.b.layout().skill("old")).unwrap());
    assert_eq!(p.b.reads("old"), None);
    fs::remove_path(&hook).unwrap();
    assert_eq!(run(&p.b).sent, moves(&[("audit", Change::Added)]));
}

#[test]
fn an_edited_download_stays_disabled_when_its_removal_arrives() {
    let p = pair();
    crate::action::global::add(&p.a.ctx, &from("owner/humanizer", None)).unwrap();
    run(&p.a);
    run(&p.b);
    disable(&p.b, "humanizer");
    let edited = p.b.layout().download("humanizer", OLD).join("SKILL.md");
    fs::write_text(&edited, "mine").unwrap();
    remove(&p.a, "humanizer");
    run(&p.a);

    run(&p.b);

    let config = Global::read(&p.b.ctx).unwrap().config;
    assert!(config.disabled.contains("humanizer"));
    assert_eq!(p.b.reads("humanizer"), None);
}

#[test]
fn a_file_saved_while_a_folder_is_cleaned_keeps_it() {
    let (_guard, dir) = canonical_temp_dir();
    let skill = dir.join("old");
    fs::ensure_dir(&skill.join("__pycache__")).unwrap();
    fs::write_text(&skill.join("late.md"), "saved").unwrap();

    clean_folder(&skill);

    assert!(!fs::exists(&skill.join("__pycache__")).unwrap());
    assert_eq!(
        fs::read_text(&skill.join("late.md")).unwrap().as_deref(),
        Some("saved")
    );
}

#[test]
fn an_empty_folder_somebody_just_made_stays() {
    let p = pair();
    p.a.write("notes", "one");
    run(&p.a);
    fs::ensure_dir(&p.a.layout().skill("fresh/scripts")).unwrap();

    run(&p.a);

    assert!(fs::exists(&p.a.layout().skill("fresh/scripts")).unwrap());
}
