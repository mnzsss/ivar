#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use camino::{Utf8Path, Utf8PathBuf};

use crate::action::global::fixture::Machine;
use crate::action::global::sync::Moved;
use crate::action::global::{Change, Global, status, sync};
use crate::error::WriteHuman;
use crate::git::linked;
use crate::infra::fs;
use crate::test_support::canonical_temp_dir;

fn bare(root: &Utf8Path) -> Utf8PathBuf {
    let remote = root.join("remote.git");
    let result = std::process::Command::new("git")
        .args(["init", "--bare", "--initial-branch=main", remote.as_str()])
        .output()
        .unwrap();
    assert!(result.status.success());
    remote
}

fn write(machine: &Machine, id: &str, text: &str) {
    fs::ensure_dir(&machine.layout().skill(id)).unwrap();
    fs::write_text(
        &machine.layout().skill(id).join("SKILL.md"),
        &format!("---\nname: {id}\ndescription: {id}\n---\n\n{text}\n"),
    )
    .unwrap();
}

fn waiting(machine: &Machine) -> Moved {
    Global::read(&machine.ctx)
        .unwrap()
        .pending()
        .unwrap()
        .unwrap()
}

fn expected(items: &[(&str, Change)]) -> Moved {
    items.iter().map(|(id, c)| ((*id).to_owned(), *c)).collect()
}

fn json(machine: &Machine) -> serde_json::Value {
    serde_json::to_value(&status(&machine.ctx).unwrap().value).unwrap()
}

fn text(machine: &Machine) -> String {
    let mut bytes = Vec::new();
    status(&machine.ctx)
        .unwrap()
        .value
        .write_human(&mut bytes)
        .unwrap();
    String::from_utf8(bytes).unwrap()
}

fn git(machine: &Machine, args: &[&str]) {
    let repo = machine.layout().repo();
    let out = std::process::Command::new("git")
        .args(["-C", repo.as_str()])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
}

#[test]
fn status_says_what_is_not_in_the_repository_yet() {
    let (_guard, root) = canonical_temp_dir();
    let remote = bare(&root);
    let first = Machine::new();
    let second = Machine::new();
    first.link(&remote);
    second.link(&remote);
    write(&first, "notes", "one");
    write(&first, "old", "one");

    assert_eq!(
        waiting(&first),
        expected(&[("notes", Change::Added), ("old", Change::Added)])
    );

    sync(&first.ctx).unwrap();
    sync(&second.ctx).unwrap();
    write(&second, "other", "x");
    sync(&second.ctx).unwrap();
    linked::fetch(&first.layout().repo()).unwrap();
    assert!(waiting(&first).is_empty());

    write(&first, "new", "one");
    write(&first, "notes", "two");
    fs::remove_path(&first.layout().skill("old")).unwrap();
    let before = expected(&[
        ("new", Change::Added),
        ("notes", Change::Updated),
        ("old", Change::Removed),
    ]);
    assert_eq!(waiting(&first), before);
    assert!(text(&first).contains(
        "Not sent yet: new (added), notes (updated), old (removed). `ivar skill sync -g` sends it."
    ));

    git(&first, &["add", "-A"]);
    git(&first, &["commit", "-q", "-m", "x"]);
    assert_eq!(waiting(&first), before);

    git(
        &first,
        &["remote", "set-url", "origin", "/nonexistent/place.git"],
    );
    assert!(sync(&first.ctx).is_err());
    assert_eq!(waiting(&first), before);
}

#[test]
fn what_both_machines_have_is_not_waiting() {
    let (_guard, root) = canonical_temp_dir();
    let remote = bare(&root);
    let first = Machine::new();
    let second = Machine::new();
    first.link(&remote);
    second.link(&remote);
    for machine in [&first, &second] {
        crate::action::global::add(
            &machine.ctx,
            &crate::action::global::fixture::from("owner/humanizer", None),
        )
        .unwrap();
    }
    write(&first, "notes", "one");
    write(&second, "notes", "two");
    sync(&first.ctx).unwrap();

    assert!(sync(&second.ctx).is_err());

    assert_eq!(waiting(&second), expected(&[("notes", Change::Added)]));
}

#[test]
fn a_removed_env_is_waiting_when_the_rest_already_arrived() {
    let (_guard, root) = canonical_temp_dir();
    let remote = bare(&root);
    let first = Machine::new();
    let second = Machine::new();
    first.link(&remote);
    second.link(&remote);
    write(&first, "notes", "one");
    fs::write_text(&first.layout().skill("notes/.env"), "SECRET=").unwrap();
    git(&first, &["add", "-f", "skills/notes"]);
    git(&first, &["commit", "-q", "-m", "x"]);
    sync(&first.ctx).unwrap();
    sync(&second.ctx).unwrap();
    write(&second, "notes", "two");
    sync(&second.ctx).unwrap();
    linked::fetch(&first.layout().repo()).unwrap();
    write(&first, "notes", "two");

    // The text of a `.env` is never sent.
    fs::write_text(&first.layout().skill("notes/.env"), "SECRET=1").unwrap();
    assert!(waiting(&first).is_empty());

    fs::remove_path(&first.layout().skill("notes/.env")).unwrap();
    assert_eq!(waiting(&first), expected(&[("notes", Change::Updated)]));
}

#[test]
fn a_skill_that_is_only_leftovers_is_waiting_as_removed() {
    let (_guard, root) = canonical_temp_dir();
    let remote = bare(&root);
    let machine = Machine::new();
    machine.link(&remote);
    write(&machine, "gone", "x");
    write(&machine, "linked", "x");
    write(&machine, "plain", "x");
    sync(&machine.ctx).unwrap();

    fs::remove_path(&machine.layout().skill("gone/SKILL.md")).unwrap();
    fs::ensure_dir(&machine.layout().skill("gone/__pycache__")).unwrap();
    fs::write_text(&machine.layout().skill("gone/__pycache__/a.pyc"), "x").unwrap();
    let target = root.join("elsewhere");
    fs::ensure_dir(&target).unwrap();
    fs::write_text(&target.join("SKILL.md"), "x").unwrap();
    fs::remove_path(&machine.layout().skill("linked")).unwrap();
    fs::create_symlink(&target, &machine.layout().skill("linked")).unwrap();
    fs::ensure_dir(&machine.layout().skills().join(".archive")).unwrap();
    fs::write_text(&machine.layout().skills().join(".archive/a.md"), "x").unwrap();

    assert_eq!(
        waiting(&machine),
        expected(&[("gone", Change::Removed), ("linked", Change::Removed)])
    );
    sync(&machine.ctx).unwrap();
    assert!(waiting(&machine).is_empty());
}

#[test]
fn what_a_sync_never_sends_is_not_waiting() {
    let (_guard, root) = canonical_temp_dir();
    let remote = bare(&root);
    let machine = Machine::new();
    machine.link(&remote);
    write(&machine, "notes", "x");
    sync(&machine.ctx).unwrap();

    fs::write_text(&machine.layout().skill("notes/.env"), "SECRET=1").unwrap();
    for id in ["committed", "bare", "dangling"] {
        write(&machine, id, "x");
    }
    let skills = machine.layout().skills();
    for id in ["committed", "bare"] {
        let dir = skills.join(id);
        let out = std::process::Command::new("git")
            .args(["init", "-q", dir.as_str()])
            .output()
            .unwrap();
        assert!(out.status.success());
    }
    let dir = skills.join("committed");
    for args in [
        vec!["add", "-A"],
        vec![
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.com",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "x",
        ],
    ] {
        let out = std::process::Command::new("git")
            .args(["-C", dir.as_str()])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
    }
    fs::write_text(
        &skills.join("dangling/.git"),
        "gitdir: /nonexistent/nowhere\n",
    )
    .unwrap();

    assert!(waiting(&machine).is_empty());
}

#[test]
fn the_last_skill_removed_is_still_told() {
    let (_guard, root) = canonical_temp_dir();
    let remote = bare(&root);
    let machine = Machine::new();
    machine.link(&remote);
    write(&machine, "only", "x");
    sync(&machine.ctx).unwrap();
    fs::remove_path(&machine.layout().skill("only")).unwrap();

    assert!(text(&machine).contains("Not sent yet: only (removed)."));

    let (_hall_guard, hall) = crate::test_support::seeded_hall();
    let ctx = crate::action::Ctx::new(hall).with_home(Some(machine.home.clone()));
    let outcome = crate::action::skill::status::status(&ctx).unwrap();
    let mut bytes = Vec::new();
    outcome.value.write_human(&mut bytes).unwrap();
    let shown = String::from_utf8(bytes).unwrap();
    assert!(shown.contains("Not sent yet: only (removed)."), "{shown}");
    let value = serde_json::to_value(&outcome.value).unwrap();
    assert_eq!(value["global"]["pending"]["only"], "removed");
}

#[test]
fn nothing_is_waiting_without_a_repository_or_after_a_sync() {
    let machine = Machine::new();
    write(&machine, "notes", "x");
    let value = json(&machine);
    assert!(value.get("pending").is_none());
    assert!(!text(&machine).contains("Not sent yet"));

    let (_guard, root) = canonical_temp_dir();
    let linked_machine = Machine::new();
    linked_machine.link(&bare(&root));
    write(&linked_machine, "notes", "x");
    sync(&linked_machine.ctx).unwrap();
    assert_eq!(json(&linked_machine)["pending"], serde_json::json!({}));
    assert!(!text(&linked_machine).contains("Not sent yet"));
}

#[test]
fn status_shows_the_skills_when_git_cannot_answer() {
    let (_guard, root) = canonical_temp_dir();
    let machine = Machine::new();
    machine.link(&bare(&root));
    write(&machine, "notes", "x");
    sync(&machine.ctx).unwrap();
    fs::write_text(&machine.layout().repo().join(".git/index"), "garbage").unwrap();

    let outcome = status(&machine.ctx).unwrap();
    assert_eq!(outcome.value.view.skills[0].id, "notes");
    assert!(outcome.value.pending.is_none());
    let warning = outcome.warnings.first().unwrap();
    assert_eq!(warning.code, "skill.global.pending_unknown");
    assert!(warning.is_advisory());
    assert!(
        serde_json::to_value(&outcome.value)
            .unwrap()
            .get("pending")
            .is_none()
    );

    let (_hall_guard, hall) = crate::test_support::seeded_hall();
    let ctx = crate::action::Ctx::new(hall).with_home(Some(machine.home.clone()));
    let beside = crate::action::skill::status::status(&ctx).unwrap();
    assert!(beside.value.global.unwrap().pending.is_none());
    assert!(
        beside
            .warnings
            .iter()
            .any(|w| w.code == "skill.global.pending_unknown" && w.is_advisory())
    );
}

#[test]
fn a_sent_skill_that_became_a_repository_is_still_waiting() {
    let (_guard, root) = canonical_temp_dir();
    let machine = Machine::new();
    machine.link(&bare(&root));
    write(&machine, "notes", "one");
    sync(&machine.ctx).unwrap();
    crate::test_support::git(&machine.layout().skill("notes"), &["init", "-q"]);
    write(&machine, "notes", "two");

    assert_eq!(waiting(&machine), expected(&[("notes", Change::Updated)]));
    let shown = text(&machine);
    assert!(shown.contains("Not sent yet: notes (updated)."), "{shown}");

    let result = sync(&machine.ctx).unwrap();

    assert_eq!(result.value.sent, expected(&[("notes", Change::Updated)]));
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    assert!(waiting(&machine).is_empty());
}

#[test]
fn a_folder_that_cannot_be_read_does_not_hide_the_other_skills() {
    use std::os::unix::fs::PermissionsExt;
    let (_guard, root) = canonical_temp_dir();
    let machine = Machine::new();
    machine.link(&bare(&root));
    write(&machine, "notes", "one");
    let data = machine.layout().skill("notes/data");
    fs::ensure_dir(&data).unwrap();
    fs::write_text(&data.join("a.txt"), "sent").unwrap();
    write(&machine, "other", "one");
    sync(&machine.ctx).unwrap();
    write(&machine, "other", "two");
    fs::remove_path(&machine.layout().skill("notes/SKILL.md")).unwrap();
    let chmod = |mode| {
        std::fs::set_permissions(&data, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    chmod(0o000);
    if fs::read_dir(&data).is_ok() {
        chmod(0o755);
        return;
    }

    let pending = Global::read(&machine.ctx).unwrap().pending();
    chmod(0o755);

    assert_eq!(
        pending.unwrap().unwrap(),
        expected(&[("notes", Change::Updated), ("other", Change::Updated)])
    );
}
