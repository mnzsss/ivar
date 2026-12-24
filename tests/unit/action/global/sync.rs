#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::action::global::fixture::{Hook, Machine, NEW, OLD, bare, from, write_skill};
use crate::action::skill::toggle::ToggleInput;
use crate::infra::fs;
use crate::store::layout::GlobalLayout;
use crate::test_support::{canonical_temp_dir, write_executable};

pub(super) const SENDING: &str = "sending the global skills";
const FETCHING: &str = "fetching the global skills";

/// Two machines linked to one empty repository.
pub(super) struct Pair {
    _guard: tempfile::TempDir,
    pub(super) remote: Utf8PathBuf,
    pub(super) a: Machine,
    pub(super) b: Machine,
}

pub(super) fn pair() -> Pair {
    let (guard, root) = canonical_temp_dir();
    let remote = bare(&root);
    let (a, b) = (Machine::new(), Machine::new());
    a.link(&remote);
    b.link(&remote);
    Pair {
        _guard: guard,
        remote,
        a,
        b,
    }
}

pub(super) fn run(machine: &Machine) -> GlobalSync {
    sync(&machine.ctx).unwrap().value
}

pub(super) fn moves(items: &[(&str, Change)]) -> Moved {
    items.iter().map(|(id, c)| ((*id).to_owned(), *c)).collect()
}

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

fn commits(remote: &Utf8Path) -> String {
    let out = std::process::Command::new("git")
        .args(["-C", remote.as_str(), "rev-list", "--count", "main"])
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap()
}

fn set_notes(machine: &Machine, first: &str, last: &str) {
    machine.write("notes", &format!("{first}\n\nb\n\nc\n\n{last}"));
}

fn toggle(machine: &Machine, id: &str) {
    let input = ToggleInput {
        skill: id.to_owned(),
    };
    crate::action::global::disable(&machine.ctx, &input).unwrap();
}

fn add(machine: &Machine, repo: &str, path: Option<&str>) {
    crate::action::global::add(&machine.ctx, &from(repo, path)).unwrap();
}

#[test]
fn without_a_repository_only_reports_local_skills() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = crate::action::Ctx::new(home.clone()).with_home(Some(home));
    let result = sync(&ctx).unwrap();
    assert!(result.value.origin.is_none());
    assert!(result.value.received.is_empty());
    assert!(result.value.sent.is_empty());
}

#[test]
fn two_machines_share_a_skill_through_a_repository() {
    let p = pair();
    p.a.write("notes", "Notes");

    let sent = run(&p.a);
    let received = run(&p.b);

    assert_eq!(sent.sent.get("notes"), Some(&Change::Added));
    assert_eq!(received.received.get("notes"), Some(&Change::Added));
    assert_eq!(p.b.keeps("notes"), p.a.keeps("notes"));
}

#[test]
fn each_machine_gets_what_the_other_has() {
    let p = pair();
    p.a.write("notes", "one");
    add(&p.a, "owner/toolkit", Some("skills/lint"));
    p.b.write("audit", "one");
    for machine in [&p.a, &p.b, &p.a] {
        run(machine);
    }
    for machine in [&p.a, &p.b] {
        for id in ["notes", "lint", "audit"] {
            assert!(machine.reads(id).is_some(), "{id}");
        }
    }
    let next = sync(&p.b.ctx).unwrap();
    assert!(next.value.received.is_empty() && next.value.sent.is_empty());
    assert!(next.warnings.is_empty(), "{:?}", next.warnings);
}

#[test]
fn a_sync_with_nothing_to_do_makes_no_commit() {
    let p = pair();
    p.a.write("notes", "one");
    p.b.write("audit", "one");
    for machine in [&p.a, &p.b, &p.a] {
        run(machine);
    }
    let before = commits(&p.remote);
    for _ in 0..3 {
        run(&p.a);
        run(&p.b);
    }
    assert_eq!(commits(&p.remote), before);
    assert_eq!(p.a.head(), p.b.head());
}

#[test]
fn a_change_and_a_removal_reach_the_other_machine() {
    let p = pair();
    p.a.write("notes", "one");
    p.a.write("old", "one");
    run(&p.a);
    run(&p.b);
    toggle(&p.b, "old");
    fs::ensure_dir(&p.b.layout().skill("old/__pycache__")).unwrap();
    p.a.write("notes", "two");
    fs::remove_path(&p.a.layout().skill("old")).unwrap();
    run(&p.a);

    let result = sync(&p.b.ctx).unwrap();

    assert_eq!(
        result.value.received,
        moves(&[("notes", Change::Updated), ("old", Change::Removed)])
    );
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    assert!(!fs::exists(&p.b.layout().skill("old")).unwrap());
    assert!(Global::read(&p.b.ctx).unwrap().config.disabled.is_empty());
}

#[test]
fn a_removed_skill_is_cleaned_with_leftovers_at_any_depth() {
    let p = pair();
    p.a.write("old", "one");
    fs::ensure_dir(&p.a.layout().skill("old/scripts")).unwrap();
    fs::write_text(&p.a.layout().skill("old/scripts/run.py"), "print()").unwrap();
    run(&p.a);
    run(&p.b);
    let cache = p.b.layout().skill("old/scripts/__pycache__");
    fs::ensure_dir(&cache).unwrap();
    fs::write_text(&cache.join("run.pyc"), "x").unwrap();
    fs::remove_path(&p.a.layout().skill("old")).unwrap();
    run(&p.a);

    let result = sync(&p.b.ctx).unwrap();

    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    assert!(!fs::exists(&p.b.layout().skill("old")).unwrap());
}

#[test]
fn a_skill_disabled_on_one_machine_stays_so_when_it_changes_and_only_there() {
    let p = pair();
    p.a.write("notes", "one");
    run(&p.a);
    run(&p.b);
    toggle(&p.a, "notes");
    p.b.write("notes", "two");
    run(&p.b);
    run(&p.a);

    assert_eq!(p.a.keeps("notes"), p.b.keeps("notes"));
    assert!(p.a.keeps("notes").unwrap().contains("two"));
    assert_eq!(p.a.reads("notes"), None);
    assert_eq!(p.b.reads("notes"), p.b.keeps("notes"));
}

#[test]
fn what_an_agent_writes_during_a_sync_is_kept_and_sent() {
    let p = pair();
    set_notes(&p.a, "a", "d");
    run(&p.a);
    run(&p.b);
    set_notes(&p.a, "theirs", "d");
    run(&p.a);
    let layout = p.b.layout();
    let ctx = Hook::ctx(&p.b.ctx, move |step, count| {
        if step == FETCHING && count == 1 {
            write_skill(&layout, "notes", "a\n\nb\n\nc\n\nagent");
        }
    });

    let result = sync(&ctx).unwrap().value;

    assert_eq!(result.received, moves(&[("notes", Change::Updated)]));
    assert_eq!(result.sent, moves(&[("notes", Change::Updated)]));
    run(&p.a);
    for machine in [&p.a, &p.b] {
        let text = machine.keeps("notes").unwrap();
        assert!(text.contains("theirs") && text.contains("agent"), "{text}");
    }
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

fn write_pointer(machine: &Machine, version: &str) {
    fs::ensure_dir(&machine.layout().skill("lint")).unwrap();
    fs::write_text(
        &machine.layout().skill("lint/SKILL.md"),
        &format!(
            "---\nname: lint\ndescription: lint\nsource:\n  repo: owner/toolkit\n  path: skills/lint\n  ref: HEAD\n{version}---\n"
        ),
    )
    .unwrap();
}

#[test]
fn a_pointer_without_a_version_gets_the_same_one_on_every_machine() {
    let p = pair();
    write_pointer(&p.a, "");
    run(&p.a);
    let later =
        p.b.ctx
            .clone()
            .with_commit_resolver(|_, _| Ok(NEW.to_owned()));

    sync(&later).unwrap();

    for machine in [&p.a, &p.b] {
        assert!(machine.reads("lint").unwrap().contains(OLD));
    }
}

#[test]
fn a_pointer_that_names_no_whole_commit_is_installed_and_gets_one() {
    for version in ["  sha: main\n", "  sha: abc1234\n"] {
        let p = pair();
        write_pointer(&p.a, version);

        let result = sync(&p.a.ctx).unwrap();

        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        assert!(p.a.reads("lint").unwrap().contains(OLD), "{version}");
        assert!(p.a.keeps("lint").unwrap().contains(OLD), "{version}");
    }
}

#[test]
fn a_skill_that_cannot_be_downloaded_keeps_the_version_it_had() {
    let p = pair();
    add(&p.a, "owner/toolkit", Some("skills/lint"));
    run(&p.a);
    run(&p.b);
    let newer =
        p.a.ctx
            .clone()
            .with_commit_resolver(|_, _| Ok(NEW.to_owned()));
    let input = crate::action::skill::update::UpdateInput {
        skills: vec!["lint".to_owned()],
    };
    crate::action::global::update(&newer, &input).unwrap();
    p.a.write("notes", "one");
    run(&p.a);
    let offline =
        p.b.ctx
            .clone()
            .with_tarball_fetcher(|_, _| Err(Failure::failed("test.offline", "offline")));

    let result = sync(&offline).unwrap();

    let warned = result
        .warnings
        .iter()
        .map(|w| (w.code, w.subject.as_str()))
        .collect::<Vec<_>>();
    assert_eq!(warned, [("skill.global.download_failed", "lint")]);
    assert!(p.b.reads("notes").is_some());
    assert!(p.b.reads("lint").unwrap().contains(OLD));
    run(&p.b);
    assert!(p.b.reads("lint").unwrap().contains(NEW));
}

#[test]
fn a_skill_that_cannot_be_read_is_told_with_the_way_out() {
    let p = pair();
    p.a.write("notes", "one");
    fs::ensure_dir(&p.a.layout().skill("broken")).unwrap();
    fs::write_text(&p.a.layout().skill("broken/SKILL.md"), "no header").unwrap();

    let result = sync(&p.a.ctx).unwrap();

    let warning = result
        .warnings
        .iter()
        .find(|w| w.code == "skill.unreadable")
        .unwrap();
    assert!(
        warning.what.contains("ivar skill remove -g broken"),
        "{}",
        warning.what
    );
    assert_eq!(result.value.sent.get("notes"), Some(&Change::Added));
}

#[test]
fn a_repository_in_the_middle_of_something_is_left_alone() {
    let p = pair();
    p.a.write("notes", "one");
    run(&p.a);
    p.a.repo_git(&["checkout", "--quiet", "--detach"]);
    p.a.write("notes", "two");
    let head = p.a.head();

    let failure = sync(&p.a.ctx).unwrap_err();

    assert_eq!(failure.code, "skill.global.repository_busy");
    assert_eq!(
        failure.what,
        "the global repository cannot take a commit: HEAD is detached"
    );
    assert_eq!(
        failure.fix_actions.first().unwrap().what,
        format!(
            "Finish or undo it with git in `{}`, then sync again.",
            p.a.layout().repo()
        )
    );
    assert_eq!(p.a.head(), head);
}

#[test]
fn a_skills_folder_that_is_a_link_is_refused_before_any_commit() {
    let p = pair();
    p.a.write("notes", "one");
    run(&p.a);
    let head = p.a.head();
    let skills = p.a.layout().skills();
    let elsewhere = p.a.home.join("elsewhere");
    fs::rename(&skills, &elsewhere).unwrap();
    fs::create_symlink(&elsewhere, &skills).unwrap();

    let failure = sync(&p.a.ctx).unwrap_err();

    let expected = Global::read(&p.a.ctx).unwrap().skills().unwrap_err();
    assert_eq!(failure.code, expected.code);
    assert_eq!(failure.what, expected.what);
    assert_eq!(p.a.head(), head);
}

#[test]
fn a_commit_a_hook_refuses_stops_the_sync_in_the_hook_s_own_words() {
    let p = pair();
    write_executable(
        &p.a.layout().repo().join(".git/hooks/pre-commit"),
        "#!/bin/sh\necho 'the hook says no' >&2\nexit 1\n",
    );
    p.a.repo_git(&["config", "core.hooksPath", ".git/hooks"]);
    p.a.write("notes", "one");

    let failure = sync(&p.a.ctx).unwrap_err();

    let text = serde_json::to_string(&failure).unwrap();
    assert!(text.contains("the hook says no"), "{text}");
}

fn entries(dir: &Utf8Path) -> usize {
    if fs::exists(dir).unwrap() {
        fs::read_dir(dir).unwrap().len()
    } else {
        0
    }
}

#[test]
fn a_refused_sync_leaves_nothing_behind() {
    let p = pair();
    p.a.write("notes", "one");
    run(&p.a);
    run(&p.b);
    p.a.write("notes", "here");
    p.b.write("notes", "there");
    run(&p.a);

    let failure = sync(&p.b.ctx).unwrap_err();

    assert_eq!(failure.code, "skill.global.conflict");
    assert_eq!(entries(&p.b.layout().staging()), 0);
    assert_eq!(entries(&p.b.layout().repo().join(".git/worktrees")), 0);
}

#[test]
fn without_a_repository_it_brings_back_what_this_machine_lost() {
    let machine = Machine::new();
    add(&machine, "owner/toolkit", Some("skills/lint"));
    let version = machine.layout().download("lint", OLD);
    fs::remove_path(&version).unwrap();
    fs::remove_path(&machine.home.join(".claude/skills/lint")).unwrap();

    run(&machine);

    assert!(fs::exists(&version).unwrap());
    assert!(machine.reads("lint").unwrap().contains(OLD));
}

#[test]
fn the_progress_line_never_covers_a_question_of_ssh() {
    for address in ["git@host:a/b.git", "ssh://git@host/a.git", "host:a"] {
        assert!(is_ssh(address), "{address}");
    }
    for address in [
        "https://host/a.git",
        "http://host/a.git",
        "file:///a/b.git",
        "/a:b/c",
    ] {
        assert!(!is_ssh(address), "{address}");
    }

    // An ssh that answers from this disk, and notes each time it is run.
    let (_guard, root) = canonical_temp_dir();
    let remote = bare(&root);
    let (log, ssh) = (root.join("log"), root.join("ssh"));
    write_executable(
        &ssh,
        &format!("#!/bin/sh\necho ssh >> '{log}'\nfor last; do :; done\neval \"$last\"\n"),
    );
    let machine = Machine::new();
    machine.link(Utf8Path::new(&format!("host.invalid:{remote}")));
    machine.repo_git(&["config", "core.sshCommand", ssh.as_str()]);
    machine.repo_git(&["config", "ssh.variant", "ssh"]);
    machine.write("notes", "one");
    let lines = Arc::new(Mutex::new(Vec::new()));
    let (seen, read) = (lines.clone(), log.clone());
    let ctx = Hook::ctx(&machine.ctx, move |step, _| {
        let mut seen = seen.lock().unwrap();
        let ran = fs::read_text(&read).unwrap().unwrap_or_default();
        let _ = fs::remove_path(&read);
        seen.extend(ran.lines().map(str::to_owned));
        seen.push(step.to_owned());
    });

    sync(&ctx).unwrap();

    let ran = lines.lock().unwrap().clone();
    assert!(ran.iter().any(|line| line == "ssh"), "{ran:?}");
    let mut shown = false;
    for line in &ran {
        match line.as_str() {
            "ssh" => assert!(!shown, "{ran:?}"),
            step => shown = step != "clear",
        }
    }
    assert_eq!(ran.last().map(String::as_str), Some("clear"));

    let other = Machine::new();
    other.link(&remote);
    run(&other);
    other.write("notes", "there");
    run(&other);
    machine.write("notes", "here");
    lines.lock().unwrap().clear();
    assert_eq!(sync(&ctx).unwrap_err().code, "skill.global.conflict");
    assert_eq!(
        lines.lock().unwrap().last().map(String::as_str),
        Some("clear")
    );
}
