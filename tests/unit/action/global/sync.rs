#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::action::global::fixture::Machine;
use crate::infra::fs;
use crate::test_support::canonical_temp_dir;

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
    let (_guard, root) = canonical_temp_dir();
    let remote = root.join("remote.git");
    let result = std::process::Command::new("git")
        .args(["init", "--bare", "--initial-branch=main", remote.as_str()])
        .status()
        .unwrap();
    assert!(result.success());
    let first = Machine::new();
    let second = Machine::new();
    first.link(&remote);
    second.link(&remote);
    fs::ensure_dir(&first.layout().skill("notes")).unwrap();
    fs::write_text(
        &first.layout().skill("notes/SKILL.md"),
        "---\nname: notes\ndescription: notes\n---\n\nNotes\n",
    )
    .unwrap();

    let sent = sync(&first.ctx).unwrap();
    let received = sync(&second.ctx).unwrap();

    assert_eq!(sent.value.sent.get("notes"), Some(&Change::Added));
    assert_eq!(received.value.received.get("notes"), Some(&Change::Added));
    assert_eq!(
        second.keeps("notes"),
        Some("---\nname: notes\ndescription: notes\n---\n\nNotes\n".into())
    );
}
