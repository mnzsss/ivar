#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! A sync that was stopped, or that meets what one left.

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::action::global::fixture::{Hook, Machine, OLD, from, skill_text};
use crate::action::global::fixture::{Pair, moves, pair, run};
use crate::action::global::receive::clean_folder;
use crate::action::skill::toggle::ToggleInput;
use crate::error::Report;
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

/// Whether `result` complains that `old` cannot be read.
fn old_is_unreadable(result: &Report<GlobalSync>) -> bool {
    result
        .warnings
        .iter()
        .any(|warning| serde_json::to_string(warning).unwrap().contains("SKILL.md"))
}

#[test]
fn an_empty_folder_a_failed_removal_left_goes_on_the_next_sync() {
    let p = removed_there();
    run(&p.a);
    run(&p.b);
    fs::ensure_dir(&p.b.layout().skill("old")).unwrap();

    let result = sync(&p.b.ctx).unwrap();

    assert!(!old_is_unreadable(&result), "{:?}", result.warnings);
    assert!(!fs::exists(&p.b.layout().skill("old")).unwrap());
}

#[cfg(unix)]
#[test]
fn a_removal_the_disk_refused_is_finished_once_it_allows_it() {
    use std::os::unix::fs::PermissionsExt;

    let p = removed_there();
    run(&p.a);
    let skills = p.b.layout().skills();
    let allow = |mode| {
        std::fs::set_permissions(&skills, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    allow(0o555);
    // Root writes whatever the mode says, so there is nothing to refuse.
    if fs::ensure_dir(&skills.join("probe")).is_ok() {
        allow(0o755);
        return;
    }
    let refused = sync(&p.b.ctx);
    allow(0o755);
    refused.unwrap();
    assert!(fs::exists(&p.b.layout().skill("old")).unwrap());

    let result = sync(&p.b.ctx).unwrap();

    assert!(!old_is_unreadable(&result), "{:?}", result.warnings);
    assert!(!fs::exists(&p.b.layout().skill("old")).unwrap());
}

#[test]
fn an_old_skill_folder_with_a_written_file_stays() {
    let p = removed_there();
    run(&p.a);
    run(&p.b);
    let file = p.b.layout().skill("old/notes.md");
    fs::ensure_dir(&p.b.layout().skill("old")).unwrap();
    fs::write_text(&file, "mine").unwrap();

    let result = sync(&p.b.ctx).unwrap();

    assert!(old_is_unreadable(&result), "{:?}", result.warnings);
    assert_eq!(fs::read_text(&file).unwrap().as_deref(), Some("mine"));
}

const PRIVATE: &str = "PRIVATE-TEXT";
const NOWHERE: &str = "/nonexistent/place.git";

fn git_at(dir: &Utf8Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(["-C", dir.as_str()])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn history(machine: &Machine) -> String {
    git_at(&machine.layout().repo(), &["log", "--format=%s", "HEAD"])
}

fn assert_never_sent(p: &Pair) {
    let found = git_at(&p.remote, &["log", "--all", "--oneline", "-SPRIVATE-TEXT"]);
    assert_eq!(found, "");
}

fn journal(machine: &Machine) -> Utf8PathBuf {
    machine.layout().repo().join(".git/ivar-sync-start")
}

/// Both machines have `notes`.
fn sharing() -> Pair {
    let p = pair();
    p.a.write("notes", "one");
    run(&p.a);
    run(&p.b);
    p
}

fn delete_draft(machine: &Machine) {
    fs::remove_path(&machine.layout().skill("draft")).unwrap();
}

/// Break what `sync` reaches the repository with, and give back how to mend it.
fn cut(machine: &Machine, push_only: bool) -> impl Fn() + '_ {
    let repo = machine.layout().repo();
    let url = git_at(&repo, &["remote", "get-url", "origin"]);
    let args: &[&str] = if push_only {
        &["remote", "set-url", "--push", "origin", NOWHERE]
    } else {
        &["remote", "set-url", "origin", NOWHERE]
    };
    machine.repo_git(args);
    move || {
        if push_only {
            machine.repo_git(&["config", "--unset", "remote.origin.pushurl"]);
        } else {
            machine.repo_git(&["remote", "set-url", "origin", url.trim()]);
        }
    }
}

#[test]
fn a_sync_that_cannot_reach_the_repository_leaves_no_commit() {
    for push_only in [false, true] {
        let p = sharing();
        p.a.write("draft", PRIVATE);
        let head = p.a.head();
        let mend = cut(&p.a, push_only);

        let failure = sync(&p.a.ctx).unwrap_err();

        assert!(
            serde_json::to_string(&failure).unwrap().contains(NOWHERE),
            "{failure:?}"
        );
        assert_eq!(p.a.head(), head, "{push_only}");
        assert_eq!(p.a.keeps("draft"), Some(skill_text("draft", PRIVATE)));
        assert!(!fs::exists(&journal(&p.a)).unwrap());
        delete_draft(&p.a);
        mend();
        run(&p.a);
        assert_never_sent(&p);
    }
}

#[test]
fn what_arrived_before_a_push_failed_stays() {
    let p = sharing();
    p.b.write("other", "one");
    run(&p.b);
    p.a.write("draft", PRIVATE);
    let mend = cut(&p.a, true);

    sync(&p.a.ctx).unwrap_err();

    let tip = git_at(&p.remote, &["rev-parse", "main"]);
    assert_eq!(p.a.head().as_deref(), Some(tip.trim()));
    assert!(p.a.reads("other").is_some());
    delete_draft(&p.a);
    p.a.write("mine", "one");
    mend();
    assert_eq!(run(&p.a).sent, moves(&[("mine", Change::Added)]));
    assert_never_sent(&p);
    run(&p.b);
    assert!(p.b.reads("other").is_some() && p.b.reads("mine").is_some());
}

#[test]
fn a_removal_that_could_not_be_sent_is_not_left_staged() {
    for gone in ["notes", "notes/extra.md"] {
        let p = pair();
        p.a.write("notes", "one");
        fs::write_text(&p.a.layout().skill("notes/extra.md"), "extra").unwrap();
        run(&p.a);
        let head = p.a.head();
        fs::remove_path(&p.a.layout().skill(gone)).unwrap();
        let _mend = cut(&p.a, true);

        sync(&p.a.ctx).unwrap_err();

        assert_eq!(p.a.head(), head, "{gone}");
        let staged = git_at(&p.a.layout().repo(), &["diff", "--cached", "--name-only"]);
        assert_eq!(staged, "", "{gone}");
    }
}

/// The repository gets what `machine` sent, and `machine` no answer.
fn lose_the_answer(p: &Pair) {
    let mend = cut(&p.a, true);
    sync(&p.a.ctx).unwrap_err();
    mend();
    let refspec = format!("{}:refs/heads/main", linked::UNSENT);
    p.a.repo_git(&["push", "--quiet", p.remote.as_str(), &refspec]);
}

#[test]
fn a_push_that_arrived_without_an_answer_is_not_taken_for_another_machine() {
    for offline_between in [false, true] {
        let p = sharing();
        p.a.write("kept", "one");
        p.a.write("gone", "one");
        lose_the_answer(&p);
        p.a.write("kept", "two");
        fs::remove_path(&p.a.layout().skill("gone")).unwrap();
        if offline_between {
            let mend = cut(&p.a, false);
            sync(&p.a.ctx).unwrap_err();
            mend();
        }

        run(&p.a);

        run(&p.b);
        for machine in [&p.a, &p.b] {
            assert_eq!(
                machine.keeps("kept"),
                Some(skill_text("kept", "two")),
                "{offline_between}"
            );
            assert_eq!(machine.keeps("gone"), None, "{offline_between}");
        }
    }
}

#[test]
fn everything_deleted_after_a_lost_answer_to_the_first_push_stays_deleted() {
    let p = pair();
    p.a.write("gone", "one");
    lose_the_answer(&p);
    assert_eq!(p.a.head(), None);
    fs::remove_path(&p.a.layout().skill("gone")).unwrap();

    let result = run(&p.a);

    assert_eq!(result.sent, moves(&[("gone", Change::Removed)]));
    assert_eq!(p.a.keeps("gone"), None);
    run(&p.b);
    assert_eq!(p.b.keeps("gone"), None);
}

#[test]
fn a_commit_made_by_hand_stays_when_the_repository_cannot_be_reached() {
    let p = sharing();
    p.a.write("mine", "one");
    p.a.repo_git(&["add", "skills/mine"]);
    p.a.repo_git(&["commit", "-qm", "by hand"]);
    let head = p.a.head();
    p.a.write("draft", PRIVATE);
    let _mend = cut(&p.a, false);

    sync(&p.a.ctx).unwrap_err();

    assert_eq!(p.a.head(), head);
    assert!(history(&p.a).starts_with("by hand\n"));
}

/// What the commit made by hand and what arrived have in common.
#[derive(Debug, Clone, Copy)]
enum Meet {
    Nowhere,
    SameLines,
    FileHereFolderThere,
    FolderHereFileThere,
}

#[test]
fn a_commit_made_by_hand_stays_beside_what_arrived() {
    for meet in [
        Meet::Nowhere,
        Meet::SameLines,
        Meet::FileHereFolderThere,
        Meet::FolderHereFileThere,
    ] {
        let case = format!("{meet:?}");
        let p = sharing();
        let extra = |machine: &Machine| machine.layout().skill("notes/extra");
        let file = |machine: &Machine| {
            let _ = fs::remove_path(&extra(machine));
            fs::write_text(&extra(machine), "file").unwrap();
        };
        let folder = |machine: &Machine| {
            let _ = fs::remove_path(&extra(machine));
            fs::ensure_dir(&extra(machine)).unwrap();
            fs::write_text(&extra(machine).join("a.md"), "a").unwrap();
        };
        match meet {
            Meet::Nowhere => p.b.write("other", "one"),
            Meet::SameLines => p.b.write("notes", "theirs"),
            Meet::FileHereFolderThere => folder(&p.b),
            Meet::FolderHereFileThere => file(&p.b),
        }
        run(&p.b);
        let readme = p.a.layout().repo().join("README.md");
        fs::write_text(&readme, "by hand").unwrap();
        match meet {
            Meet::Nowhere => {}
            Meet::SameLines => p.a.write("notes", "mine"),
            Meet::FileHereFolderThere => file(&p.a),
            Meet::FolderHereFileThere => folder(&p.a),
        }
        p.a.repo_git(&["add", "-A"]);
        p.a.repo_git(&["commit", "-qm", "by hand"]);
        // The disk already has what is about to arrive.
        match meet {
            Meet::Nowhere => {}
            Meet::SameLines => p.a.write("notes", "theirs"),
            Meet::FileHereFolderThere => folder(&p.a),
            Meet::FolderHereFileThere => file(&p.a),
        }
        p.a.write("draft", PRIVATE);
        let mend = cut(&p.a, true);

        sync(&p.a.ctx).unwrap_err();

        assert!(history(&p.a).contains("by hand\n"), "{case}");
        let files = linked::files(&p.a.layout().repo(), "HEAD").unwrap();
        assert!(files.contains(&"README.md".into()), "{case}: {files:?}");
        assert!(
            !files.iter().any(|f| f.starts_with("skills/draft")),
            "{case}"
        );
        let found = git_at(
            &p.a.layout().repo(),
            &["log", "--oneline", "-SPRIVATE-TEXT", "HEAD"],
        );
        assert_eq!(found, "", "{case}");
        delete_draft(&p.a);
        mend();
        run(&p.a);
        assert_never_sent(&p);
        run(&p.b);
        match meet {
            Meet::Nowhere => assert!(p.a.reads("other").is_some(), "{case}"),
            Meet::SameLines => {
                assert_eq!(p.b.keeps("notes"), Some(skill_text("notes", "theirs")));
            }
            Meet::FileHereFolderThere => {
                assert!(fs::exists(&extra(&p.b).join("a.md")).unwrap(), "{case}");
            }
            Meet::FolderHereFileThere => {
                assert!(fs::is_file(&extra(&p.b)).unwrap(), "{case}");
            }
        }
        let sent = git_at(&p.remote, &["log", "--format=%s", "main"]);
        assert!(sent.contains("by hand\n"), "{case}");
    }
}

/// Sync `machine` in a process that dies when it reaches `step` the `nth` time.
fn die_at(machine: &Machine, step: &'static str, nth: usize) {
    let ctx = Hook::ctx(&machine.ctx, move |reached, count| {
        if reached == step && count == nth {
            panic!("killed");
        }
    });
    let died = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| sync(&ctx)));
    assert!(died.is_err(), "{step} {nth}");
    assert!(fs::exists(&journal(machine)).unwrap());
}

const FETCHING: &str = "fetching the global skills";
const SENDING: &str = "sending the global skills";

#[test]
fn what_a_process_that_died_committed_is_undone_by_the_next_sync() {
    // While fetching, after the merge, and before it noted where it had moved
    // the branch, which only the reflog then tells.
    for (step, noted) in [(FETCHING, true), (SENDING, true), (FETCHING, false)] {
        let p = sharing();
        p.b.write("other", "one");
        run(&p.b);
        p.a.write("draft", PRIVATE);
        die_at(&p.a, step, 1);
        if !noted {
            let text = fs::read_text(&journal(&p.a)).unwrap().unwrap();
            let mut fields = text.split('\0').collect::<Vec<_>>();
            let before = *fields.first().unwrap();
            *fields.get_mut(1).unwrap() = before;
            fs::write_text(&journal(&p.a), &fields.join("\0")).unwrap();
        }
        delete_draft(&p.a);

        run(&p.a);

        assert_never_sent(&p);
        assert!(p.a.reads("other").is_some(), "{step} {noted}");
        assert!(!fs::exists(&journal(&p.a)).unwrap());
    }
}

#[test]
fn a_rollback_that_only_moved_the_branch_still_clears_the_index() {
    let p = sharing();
    let head = p.a.head().unwrap();
    p.a.write("draft", PRIVATE);
    die_at(&p.a, FETCHING, 1);
    let made = p.a.head().unwrap();
    // As a process leaves it that died between the branch and the index.
    fs::write_text(&journal(&p.a), &format!("{head}\0{made}\0{made}\0{head}\0")).unwrap();
    linked::keep_unsent(&p.a.layout().repo(), &made).unwrap();
    p.a.repo_git(&["reset", "--quiet", "--soft", &head]);
    let _mend = cut(&p.a, false);

    sync(&p.a.ctx).unwrap_err();

    assert_eq!(p.a.head(), Some(head));
    let staged = git_at(&p.a.layout().repo(), &["diff", "--cached", "--name-only"]);
    assert_eq!(staged, "");
}

#[test]
fn a_push_that_arrived_before_the_process_died_is_not_undone() {
    let p = sharing();
    p.a.write("mine", "one");
    // The second line cleared is the one of the push.
    die_at(&p.a, "clear", 2);
    let head = p.a.head();

    let result = run(&p.a);

    assert_eq!(p.a.head(), head);
    assert!(result.sent.is_empty() && result.received.is_empty());
}

#[test]
fn nothing_is_undone_when_the_branch_is_not_where_the_sync_left_it() {
    // A commit of the person on top, a start that is not in the history, and a
    // journal that cannot be read.
    for case in ["on top", "gone", "unreadable"] {
        let p = sharing();
        p.a.write("draft", PRIVATE);
        die_at(&p.a, FETCHING, 1);
        match case {
            "on top" => {
                p.a.repo_git(&["commit", "-q", "--allow-empty", "-m", "mine"])
            }
            "gone" => {
                let gone = "1".repeat(40);
                fs::write_text(&journal(&p.a), &format!("{gone}\0{gone}\0\0\0")).unwrap();
            }
            _ => fs::write_text(&journal(&p.a), "not a journal").unwrap(),
        }
        let head = p.a.head().unwrap();

        run(&p.a);

        let repo = p.a.layout().repo();
        let now = p.a.head().unwrap();
        assert_eq!(
            linked::common_ancestor(&repo, &head, &now).unwrap(),
            Some(head),
            "{case}"
        );
        assert!(!fs::exists(&journal(&p.a)).unwrap(), "{case}");
    }
}
