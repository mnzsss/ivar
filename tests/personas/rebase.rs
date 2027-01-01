//! Rebasing promoted work after its original base changes or disappears.

use camino::Utf8Path;

use super::support::{commit_slice, one_repo_hall, run_ok};
use crate::common::{git, hall_root};

#[test]
fn rebase_onto_replays_only_the_child_after_a_parent_squash_merge() {
    let (_guard, root) = hall_root();
    let origin = one_repo_hall(&root);
    run_ok(&root, &["feature", "create", "parent"]);
    run_ok(&root, &["feature", "promote", "parent", "app"]);
    commit_slice(&root, "app", "parent", "parent.txt");

    let parent = root.join(".ivar/repos/app/parent");
    std::fs::write(parent.join("parent.txt"), "updated parent work\n").unwrap();
    git(&parent, &["commit", "-am", "update parent work"]);

    run_ok(&root, &["feature", "create", "child", "--parent", "parent"]);
    run_ok(&root, &["feature", "promote", "child", "app"]);
    commit_slice(&root, "app", "child", "child.txt");

    git(
        &origin,
        &["fetch", parent.as_str(), "parent:refs/heads/parent"],
    );
    git(&origin, &["merge", "--squash", "parent"]);
    git(&origin, &["commit", "-m", "squashed parent work"]);
    git(&origin, &["branch", "-D", "parent"]);

    run_ok(&root, &["feature", "rebase", "child", "--onto", "main"]);

    let child = root.join(".ivar/repos/app/child");
    assert_replayed_commits(&child, "refs/remotes/origin/main", "child");
}

#[test]
fn rebase_onto_ignores_a_tag_named_after_the_missing_base_branch() {
    let (_guard, root) = hall_root();
    one_repo_hall(&root);
    let bare = root.join(".ivar/repos/app/.bare");
    git(&bare, &["branch", "develop", "refs/heads/main"]);
    run_ok(
        &root,
        &["feature", "create", "checkout", "--base", "develop"],
    );
    run_ok(&root, &["feature", "promote", "checkout", "app"]);
    commit_slice(&root, "app", "checkout", "checkout.txt");

    commit_slice(&root, "app", "main", "main.txt");
    for tag in ["refs/tags/develop", "refs/tags/refs/heads/develop"] {
        git(&bare, &["update-ref", tag, "refs/heads/checkout"]);
    }
    git(&bare, &["update-ref", "-d", "refs/heads/develop"]);
    git(&bare, &["update-ref", "-d", "refs/remotes/origin/develop"]);

    run_ok(
        &root,
        &[
            "feature",
            "rebase",
            "checkout",
            "--onto",
            "main",
            "--offline",
        ],
    );

    let checkout = root.join(".ivar/repos/app/checkout");
    assert_replayed_commits(&checkout, "refs/heads/main", "checkout");
}

fn assert_replayed_commits(worktree: &Utf8Path, base: &str, expected: &str) {
    git(worktree, &["merge-base", "--is-ancestor", base, "HEAD"]);
    let output = std::process::Command::new("git")
        .current_dir(worktree)
        .args(["log", "--format=%s", &format!("{base}..HEAD")])
        .envs(crate::common::temp_ceilings())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8(output.stdout).unwrap().trim(), expected);
}
