#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8Path;

use super::*;
use crate::test_support::{canonical_temp_dir, git as sh, seeded_repo};

fn out(cwd: &Utf8Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn an_edit_is_never_stashed_to_move_forward() {
    let (_guard, dir) = canonical_temp_dir();
    let repo = seeded_repo(&dir.join("repo"), "main");
    sh(&repo, &["config", "merge.autoStash", "true"]);
    std::fs::write(repo.join("f.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(repo.join("g.txt"), "g\n").unwrap();
    sh(&repo, &["add", "."]);
    sh(&repo, &["commit", "-m", "base"]);
    sh(&repo, &["switch", "-c", "newer"]);
    std::fs::write(repo.join("f.txt"), "one\nTWO\nthree\n").unwrap();
    sh(&repo, &["commit", "-am", "newer"]);
    sh(&repo, &["switch", "main"]);

    let mine = "one\nmine\nthree\n";
    std::fs::write(repo.join("f.txt"), mine).unwrap();
    assert!(fast_forward_to(&repo, "newer").is_err());
    assert_eq!(std::fs::read_to_string(repo.join("f.txt")).unwrap(), mine);
    assert_eq!(out(&repo, &["stash", "list"]), "");

    // An edit elsewhere does not stand in the way.
    std::fs::write(repo.join("f.txt"), "one\ntwo\nthree\n").unwrap();
    std::fs::write(repo.join("g.txt"), "edited\n").unwrap();
    fast_forward_to(&repo, "newer").unwrap();
    assert_eq!(
        std::fs::read_to_string(repo.join("f.txt")).unwrap(),
        "one\nTWO\nthree\n"
    );
    assert_eq!(
        std::fs::read_to_string(repo.join("g.txt")).unwrap(),
        "edited\n"
    );
}
