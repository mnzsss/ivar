//! The global instructions travel with the global skills.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use camino::Utf8PathBuf;

use crate::action::global::fixture::{Machine, Pair, pair, paste, run};
use crate::action::global::sync::{InstructionsMoved, sync};
use crate::action::global::{Change, status};
use crate::infra::fs;

const SOURCE: &str = "instructions/AGENTS.md";

fn put(machine: &Machine, path: &str, content: &str) {
    let file = machine.layout().repo().join(path);
    fs::ensure_dir(file.parent().unwrap()).unwrap();
    fs::write_text(&file, content).unwrap();
}

fn text(machine: &Machine, path: &str) -> Option<String> {
    fs::read_text(&machine.layout().repo().join(path)).unwrap()
}

fn claude(machine: &Machine) -> Utf8PathBuf {
    machine.home.join(".claude/CLAUDE.md")
}

fn pending(machine: &Machine) -> Option<Change> {
    status(&machine.ctx).unwrap().value.pending_instructions
}

fn sent(change: Change) -> Option<InstructionsMoved> {
    Some(InstructionsMoved {
        received: None,
        sent: Some(change),
    })
}

fn received(change: Change) -> Option<InstructionsMoved> {
    Some(InstructionsMoved {
        received: Some(change),
        sent: None,
    })
}

/// Send what `from` changed, take it on `to`, and see that no more moves.
fn travel(from: &Machine, to: &Machine, change: Change) {
    assert_eq!(pending(from), Some(change));
    assert_eq!(run(from).instructions, sent(change));
    assert_eq!(pending(from), None);
    let arrival = sync(&to.ctx).unwrap();
    assert_eq!(arrival.value.instructions, received(change));
    assert!(arrival.warnings.is_empty(), "{:?}", arrival.warnings);
    for machine in [from, to] {
        let again = run(machine);
        assert_eq!(again.instructions, None);
        assert!(again.received.is_empty() && again.sent.is_empty());
    }
}

#[test]
fn the_instructions_travel_and_an_edit_through_the_link_travels_back() {
    let p = pair();
    for (from, to) in [(&p.a, &p.b), (&p.b, &p.a)] {
        put(from, SOURCE, "one\n");
        travel(from, to, Change::Added);
        assert_eq!(std::fs::read_to_string(claude(to)).unwrap(), "one\n");

        std::fs::write(claude(from), "two\n").unwrap();
        travel(from, to, Change::Updated);
        assert_eq!(text(to, SOURCE).as_deref(), Some("two\n"));

        fs::remove_path(&from.layout().instructions()).unwrap();
        travel(from, to, Change::Removed);
        for machine in [from, to] {
            assert_eq!(text(machine, SOURCE), None);
            assert!(claude(machine).symlink_metadata().is_err());
        }
    }
}

#[test]
fn no_other_file_outside_the_skills_is_sent() {
    let p = pair();
    let others = ["instructions/other.md", "AGENTS.md", "README.md"];
    for file in others {
        put(&p.a, file, "private");
    }
    put(&p.a, SOURCE, "rules\n");

    run(&p.a);
    run(&p.b);

    assert_eq!(text(&p.b, SOURCE).as_deref(), Some("rules\n"));
    for file in others {
        assert_eq!(text(&p.b, file), None, "{file}");
    }
}

/// Both machines have the instructions `content`.
fn shared(content: &str) -> Pair {
    let p = pair();
    put(&p.a, SOURCE, content);
    run(&p.a);
    run(&p.b);
    p
}

#[test]
fn changes_to_different_parts_are_joined() {
    let p = shared("first\n\nkept\n\nlast\n");
    put(&p.a, SOURCE, "first of a\n\nkept\n\nlast\n");
    run(&p.a);
    put(&p.b, SOURCE, "first\n\nkept\n\nlast of b\n");

    let joined = run(&p.b);

    assert_eq!(
        joined.instructions,
        Some(InstructionsMoved {
            received: Some(Change::Updated),
            sent: Some(Change::Updated),
        })
    );
    run(&p.a);
    let expected = Some("first of a\n\nkept\n\nlast of b\n");
    assert_eq!(text(&p.a, SOURCE).as_deref(), expected);
    assert_eq!(text(&p.b, SOURCE).as_deref(), expected);
}

#[test]
fn a_conflict_stops_the_sync_and_each_command_settles_it() {
    for (theirs, picks) in [
        (Some("theirs\n"), 1),
        (Some("theirs\n"), 2),
        (None, 1),
        (None, 2),
    ] {
        let case = format!("{theirs:?} {picks}");
        let p = shared("base\n");
        match theirs {
            Some(content) => put(&p.a, SOURCE, content),
            None => fs::remove_path(&p.a.layout().instructions()).unwrap(),
        }
        run(&p.a);
        put(&p.b, SOURCE, "mine\n");

        let failure = sync(&p.b.ctx).unwrap_err();

        assert_eq!(failure.code, "skill.global.conflict", "{case}");
        assert_eq!(
            failure.what,
            format!("changed on this machine and in the repository: {SOURCE}")
        );
        assert_eq!(failure.fix_actions.len(), 2, "{case}");
        assert_eq!(text(&p.b, SOURCE).as_deref(), Some("mine\n"), "{case}");
        for action in failure.fix_actions.iter().take(picks) {
            paste(action.command.as_deref().unwrap());
            run(&p.b);
        }
        run(&p.a);
        let chosen = if picks == 2 { Some("mine\n") } else { theirs };
        assert_eq!(text(&p.a, SOURCE).as_deref(), chosen, "{case}");
        assert_eq!(text(&p.b, SOURCE).as_deref(), chosen, "{case}");
    }
}

#[test]
fn machines_that_never_synced_conflict_only_over_different_texts() {
    let p = pair();
    put(&p.a, SOURCE, "rules\n");
    run(&p.a);
    put(&p.b, SOURCE, "rules\n");

    assert_eq!(run(&p.b).instructions, None);

    let p = pair();
    put(&p.a, SOURCE, "rules\n");
    run(&p.a);
    put(&p.b, SOURCE, "other rules\n");

    let failure = sync(&p.b.ctx).unwrap_err();

    assert_eq!(failure.code, "skill.global.conflict");
    assert!(failure.what.ends_with(SOURCE), "{}", failure.what);
    assert_eq!(text(&p.b, SOURCE).as_deref(), Some("other rules\n"));
}

#[test]
fn a_skills_folder_that_is_a_repository_does_not_hold_the_instructions_back() {
    let p = pair();
    crate::test_support::git(&p.a.layout().skills(), &["init", "--quiet"]);
    put(&p.a, SOURCE, "rules\n");

    assert_eq!(pending(&p.a), Some(Change::Added));
    assert_eq!(run(&p.a).instructions, sent(Change::Added));
    assert_eq!(run(&p.b).instructions, received(Change::Added));

    put(&p.a, SOURCE, "new rules\n");
    assert_eq!(pending(&p.a), Some(Change::Updated));
}

#[test]
fn what_git_ignores_and_what_is_not_a_plain_file_is_not_sent() {
    for ignored in [true, false] {
        let p = pair();
        if ignored {
            put(&p.a, ".git/info/exclude", "/instructions/\n");
            put(&p.a, SOURCE, "rules\n");
        } else {
            let elsewhere = p.a.home.join("elsewhere.md");
            fs::write_text(&elsewhere, "rules\n").unwrap();
            let source = p.a.layout().instructions();
            fs::ensure_dir(source.parent().unwrap()).unwrap();
            fs::create_symlink(&elsewhere, &source).unwrap();
        }

        assert_eq!(pending(&p.a), None, "{ignored}");
        assert_eq!(run(&p.a).instructions, None, "{ignored}");
        run(&p.b);
        assert!(
            p.b.layout().instructions().symlink_metadata().is_err(),
            "{ignored}"
        );
        assert_eq!(claude(&p.a).symlink_metadata().is_ok(), ignored);
    }
}

/// The opt-outs of one machine hold only while no other sends instructions.
#[test]
fn instructions_from_another_machine_stop_one_that_keeps_its_own_file_back() {
    for (kept, code) in [
        ("ignored", "skill.global.ignored_file"),
        ("a link", "skill.global.unsent_file"),
        ("a link after a sync", "skill.global.unsent_file"),
    ] {
        let p = if kept == "a link after a sync" {
            shared("base\n")
        } else {
            pair()
        };
        let source = p.b.layout().instructions();
        if kept == "ignored" {
            put(&p.b, ".gitignore", "/instructions/\n");
            put(&p.b, SOURCE, "mine\n");
        } else {
            let elsewhere = p.b.home.join("elsewhere.md");
            fs::write_text(&elsewhere, "mine\n").unwrap();
            fs::ensure_dir(source.parent().unwrap()).unwrap();
            if source.symlink_metadata().is_ok() {
                fs::remove_path(&source).unwrap();
            }
            fs::create_symlink(&elsewhere, &source).unwrap();
        }
        run(&p.b);
        put(&p.a, SOURCE, "theirs\n");
        p.a.author("review");
        run(&p.a);

        let failure = sync(&p.b.ctx).unwrap_err();

        assert_eq!(failure.code, code, "{kept}");
        assert_eq!(text(&p.b, SOURCE).as_deref(), Some("mine\n"), "{kept}");
        assert_eq!(p.b.keeps("review"), None, "{kept}");

        // The way the guide gives: the rules go where the agent reads them.
        if kept == "a link after a sync" {
            p.b.repo_git(&["checkout", "--quiet", "--", SOURCE]);
        } else {
            fs::remove_path(&source).unwrap();
        }
        if claude(&p.b).symlink_metadata().is_ok() {
            fs::remove_path(&claude(&p.b)).unwrap();
        }
        fs::ensure_dir(claude(&p.b).parent().unwrap()).unwrap();
        fs::write_text(&claude(&p.b), "mine\n").unwrap();

        let synced = sync(&p.b.ctx).unwrap();

        assert!(p.b.keeps("review").is_some(), "{kept}");
        assert_eq!(text(&p.b, SOURCE).as_deref(), Some("theirs\n"), "{kept}");
        assert_eq!(
            std::fs::read_to_string(claude(&p.b)).unwrap(),
            "mine\n",
            "{kept}"
        );
        assert!(!synced.warnings.is_empty(), "{kept}");
    }
}

#[test]
fn new_instructions_staged_and_then_deleted_do_not_stop_the_ones_that_arrive() {
    let p = shared("one\n");
    fs::remove_path(&p.a.layout().instructions()).unwrap();
    run(&p.a);
    run(&p.b);
    put(&p.a, SOURCE, "from a\n");
    run(&p.a);
    put(&p.b, SOURCE, "from b\n");
    p.b.repo_git(&["add", SOURCE]);
    fs::remove_path(&p.b.layout().instructions()).unwrap();

    let result = run(&p.b);

    assert_eq!(result.instructions, received(Change::Added));
    assert_eq!(text(&p.b, SOURCE).as_deref(), Some("from a\n"));
}
