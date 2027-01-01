//! Syncs that lose the race to another machine and go another round.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;

/// Sync `ctx`, and have `other` write and send a skill at each of the first
/// `ids.len()` pushes, just before it.
fn raced(ctx: &crate::action::Ctx, other: &Machine, ids: &'static [&str]) -> Outcome<GlobalSync> {
    let (other_ctx, layout) = (other.ctx.clone(), other.layout());
    sync(&Hook::ctx(ctx, move |step, count| {
        if step == SENDING
            && let Some(id) = ids.get(count - 1)
        {
            write_skill(&layout, id, "raced");
            sync(&other_ctx).unwrap();
        }
    }))
}

#[test]
fn another_machine_can_send_at_the_same_time() {
    let p = pair();
    p.a.write("audit", "one");

    let result = raced(&p.a.ctx, &p.b, &["notes"]).unwrap().value;

    assert_eq!(result.received, moves(&[("notes", Change::Added)]));
    assert_eq!(result.sent, moves(&[("audit", Change::Added)]));
}

#[test]
fn what_arrived_before_a_lost_race_is_told() {
    let p = pair();
    p.b.write("first", "one");
    run(&p.b);
    p.a.write("audit", "one");

    let result = raced(&p.a.ctx, &p.b, &["second"]).unwrap().value;

    assert_eq!(
        result.received,
        moves(&[("first", Change::Added), ("second", Change::Added)])
    );
    assert_eq!(result.sent, moves(&[("audit", Change::Added)]));
}

/// Sync `a`, and have `b` change its skills and send that just before the
/// first push.
fn raced_with(p: &Pair, change: impl Fn(&GlobalLayout) + Send + Sync + 'static) -> GlobalSync {
    p.a.write("audit", "one");
    let (other, layout) = (p.b.ctx.clone(), p.b.layout());
    let ctx = Hook::ctx(&p.a.ctx, move |step, count| {
        if step == SENDING && count == 1 {
            change(&layout);
            sync(&other).unwrap();
        }
    });
    sync(&ctx).unwrap().value
}

#[test]
fn a_skill_new_here_that_changes_between_rounds_is_told_as_added() {
    let p = pair();
    p.b.write("first", "one");
    run(&p.b);

    let result = raced_with(&p, |layout| write_skill(layout, "first", "two"));

    assert_eq!(result.received, moves(&[("first", Change::Added)]));
    assert!(p.a.reads("first").unwrap().contains("two"));
}

#[test]
fn a_skill_that_comes_and_goes_between_rounds_is_not_told() {
    let p = pair();
    p.b.write("first", "one");
    run(&p.b);

    let result = raced_with(&p, |layout| {
        fs::remove_path(&layout.skill("first")).unwrap()
    });

    assert_eq!(result.received, Moved::new());
    assert_eq!(p.a.reads("first"), None);
}

#[test]
fn a_skill_removed_and_brought_back_between_rounds_is_told_by_what_is_left() {
    for (text, expected) in [
        ("two", moves(&[("notes", Change::Updated)])),
        ("one", Moved::new()),
    ] {
        let p = pair();
        p.a.write("notes", "one");
        run(&p.a);
        run(&p.b);
        fs::remove_path(&p.b.layout().skill("notes")).unwrap();
        run(&p.b);

        let result = raced_with(&p, move |layout| write_skill(layout, "notes", text));

        assert_eq!(result.received, expected, "{text}");
    }
}

#[test]
fn a_refusal_after_something_arrived_says_so() {
    let p = pair();
    p.a.write("notes", "one");
    run(&p.a);
    run(&p.b);
    p.b.write("first", "one");
    run(&p.b);
    p.a.write("notes", "here");
    let (other, layout) = (p.b.ctx.clone(), p.b.layout());
    let ctx = Hook::ctx(&p.a.ctx, move |step, count| {
        if step == SENDING && count == 1 {
            write_skill(&layout, "notes", "there");
            sync(&other).unwrap();
        }
    });

    let failure = sync(&ctx).unwrap_err();

    assert_eq!(failure.code, "skill.global.conflict");
    assert_eq!(
        failure.actual.as_deref(),
        Some("what was received before this is installed, and nothing was sent")
    );
    assert!(p.a.reads("first").is_some());
}

#[test]
fn a_repository_that_never_stays_still_is_given_up_on_and_nothing_is_lost() {
    let p = pair();
    p.a.write("audit", "one");

    let failure = raced(&p.a.ctx, &p.b, &["first", "second", "third"]).unwrap_err();

    assert_eq!(failure.code, "skill.global.sync_busy");
    let next = run(&p.a);
    assert_eq!(next.received, moves(&[("third", Change::Added)]));
    assert_eq!(next.sent, moves(&[("audit", Change::Added)]));
}

/// The commits of the repository that add or take away `PRIVATE-TEXT`.
fn sent_private(remote: &Utf8Path) -> String {
    let out = std::process::Command::new("git")
        .args(["-C", remote.as_str(), "log", "--all", "--oneline"])
        .arg("-SPRIVATE-TEXT")
        .output()
        .unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn text_deleted_after_a_busy_repository_is_never_sent() {
    let p = pair();
    p.a.write("audit", "PRIVATE-TEXT");
    let failure = raced(&p.a.ctx, &p.b, &["first", "second", "third"]).unwrap_err();
    assert_eq!(failure.code, "skill.global.sync_busy");
    p.a.write("audit", "one");

    run(&p.a);

    assert_eq!(sent_private(&p.remote), "");
}

#[test]
fn an_error_after_receiving_takes_the_commits_off_and_keeps_what_arrived() {
    let p = pair();
    p.b.write("theirs", "one");
    run(&p.b);
    p.a.write("audit", "PRIVATE-TEXT");
    let (layout, repo) = (p.a.layout(), p.a.layout().repo());
    let hook = repo.join(".git/hooks/pre-commit");
    p.a.repo_git(&["config", "core.hooksPath", ".git/hooks"]);
    // Gives the second commit something to do, and a hook that refuses it.
    let installed = hook.clone();
    let ctx = Hook::ctx(&p.a.ctx, move |step, count| {
        if step == FETCHING && count == 1 {
            write_skill(&layout, "late", "one");
            write_executable(&installed, "#!/bin/sh\nexit 1\n");
        }
    });

    sync(&ctx).unwrap_err();

    assert_eq!(
        p.a.head(),
        crate::git::linked::commit(&repo, crate::git::linked::REMOTE_HEAD).unwrap()
    );
    assert!(p.a.reads("theirs").is_some());
    assert!(p.a.keeps("late").is_some());
    fs::remove_path(&hook).unwrap();
    p.a.write("audit", "one");
    run(&p.a);
    assert_eq!(sent_private(&p.remote), "");
}
