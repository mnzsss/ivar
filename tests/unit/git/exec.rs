#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::infra::fs;
use crate::test_support::{seeded_repo, utf8_temp_dir};

#[test]
fn clone_bare_produces_a_bare_repository() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");

    clone_bare(origin.as_str(), &bare).unwrap();

    // A bare clone has its object database at the top level, not under
    // `.git/` — that is what makes it a valid `--git-dir`.
    assert!(bare.join("HEAD").is_file());
    assert!(bare.join("objects").is_dir());
    assert!(!bare.join(".git").exists());
}

#[test]
fn a_failing_clone_is_refused_with_the_invocation_and_gits_diagnostic() {
    let (_guard, dir) = utf8_temp_dir();

    let error =
        clone_bare(dir.join("nowhere").as_str(), &dir.join("dest")).expect_err("nothing to clone");

    match error {
        Error::Refused {
            command, detail, ..
        } => {
            assert!(command.starts_with("git clone --bare"), "was: {command}");
            assert!(!detail.is_empty(), "git said nothing about why");
        }
        other => panic!("expected Refused, got {other:?}"),
    }
}

#[test]
fn add_worktree_checks_out_the_branchs_content() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    let worktree = dir.join("api/main");

    add_worktree(&bare, &worktree, "main").unwrap();

    assert_eq!(
        std::fs::read_to_string(worktree.join("README.md")).unwrap(),
        "seed\n"
    );
}

#[test]
fn adding_a_worktree_on_a_branch_that_does_not_exist_is_refused() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();

    let error =
        add_worktree(&bare, &dir.join("wt"), "no-such-branch").expect_err("branch does not exist");

    assert!(matches!(error, Error::Refused { .. }));
}

/// A worktree path that already holds something is git's call to refuse,
/// not this module's to pre-empt. Duplicating the check here would mean two
/// answers to one question, and git's is the one that is always right.
#[test]
fn adding_a_worktree_over_an_occupied_path_is_refused_by_git() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    let occupied = dir.join("occupied");
    std::fs::create_dir_all(&occupied).unwrap();
    std::fs::write(occupied.join("something"), "here").unwrap();

    let error = add_worktree(&bare, &occupied, "main").expect_err("path is occupied");

    assert!(matches!(error, Error::Refused { .. }));
}

// -- worktree removal ----------------------------------------------------------

/// ivar clears the write bits on a default-branch checkout's root. git then
/// unregisters the worktree but cannot delete its entries, which leaves an
/// unregistered directory behind. Removal has to lift the guard itself.
#[test]
fn remove_worktree_removes_a_checkout_whose_root_is_read_only() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    let worktree = dir.join("api/main");
    add_worktree(&bare, &worktree, "main").unwrap();
    fs::clear_write_bits(&worktree).unwrap();
    assert_eq!(fs::unix_mode(&worktree).unwrap().unwrap() & 0o222, 0);

    remove_worktree(&bare, &worktree).unwrap();

    assert!(!worktree.exists(), "the checkout's files were left behind");
    assert!(
        list_worktrees(&bare)
            .unwrap()
            .iter()
            .all(|entry| entry.path != worktree)
    );
}

#[test]
fn remove_worktree_of_a_writable_checkout_leaves_nothing_behind() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    let worktree = dir.join("api/main");
    add_worktree(&bare, &worktree, "main").unwrap();

    remove_worktree(&bare, &worktree).unwrap();

    assert!(!worktree.exists());
}

// -- branch rename and worktree move ------------------------------------------
//
// `feature rename`'s two local mutations: relabel the branch, relocate the
// worktree. Both must preserve dirty, staged, and untracked content — neither
// touches the index or the working tree, only git's own bookkeeping.

#[test]
fn rename_branch_relabels_the_ref_and_updates_the_worktrees_head() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    crate::test_support::git(&bare, &["branch", "old", "main"]);
    let worktree = dir.join("api/old");
    add_worktree(&bare, &worktree, "old").unwrap();

    rename_branch(&bare, "old", "new").unwrap();

    assert!(!ref_exists(&bare, "refs/heads/old"));
    assert!(ref_exists(&bare, "refs/heads/new"));
    let head = std::process::Command::new("git")
        .args(["-C", worktree.as_str(), "symbolic-ref", "HEAD"])
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&head.stdout).trim(),
        "refs/heads/new"
    );
}

#[test]
fn rename_branch_preserves_dirty_staged_and_untracked_content() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    crate::test_support::git(&bare, &["branch", "old", "main"]);
    let worktree = dir.join("api/old");
    add_worktree(&bare, &worktree, "old").unwrap();
    std::fs::write(worktree.join("README.md"), "dirty\n").unwrap();
    std::fs::write(worktree.join("staged.txt"), "staged\n").unwrap();
    crate::test_support::git(&worktree, &["add", "staged.txt"]);
    std::fs::write(worktree.join("untracked.txt"), "untracked\n").unwrap();

    rename_branch(&bare, "old", "new").unwrap();

    let status = std::process::Command::new("git")
        .args(["-C", worktree.as_str(), "status", "--porcelain"])
        .output()
        .unwrap();
    let status = String::from_utf8_lossy(&status.stdout);
    assert!(status.contains("README.md"), "dirty edit lost: {status}");
    assert!(
        status.contains("A  staged.txt"),
        "staged file lost: {status}"
    );
    assert!(
        status.contains("?? untracked.txt"),
        "untracked file lost: {status}"
    );
}

#[test]
fn rename_branch_over_an_existing_target_is_refused() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    crate::test_support::git(&bare, &["branch", "old", "main"]);
    crate::test_support::git(&bare, &["branch", "new", "main"]);

    let error = rename_branch(&bare, "old", "new").expect_err("target already exists");

    assert!(matches!(error, Error::Refused { .. }));
}

#[test]
fn move_worktree_relocates_the_directory_and_repairs_registration() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    crate::test_support::git(&bare, &["branch", "old", "main"]);
    let from = dir.join("api/old");
    add_worktree(&bare, &from, "old").unwrap();

    let to = dir.join("api/feat/new-name");
    move_worktree(&bare, &from, &to).unwrap();

    assert!(!from.exists());
    assert_eq!(
        std::fs::read_to_string(to.join("README.md")).unwrap(),
        "seed\n"
    );
    let list = std::process::Command::new("git")
        .args(["--git-dir", bare.as_str(), "worktree", "list"])
        .output()
        .unwrap();
    let list = String::from_utf8_lossy(&list.stdout);
    assert!(
        list.contains(to.as_str()),
        "worktree not re-registered: {list}"
    );
}

#[test]
fn move_worktree_preserves_dirty_staged_and_untracked_content() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    crate::test_support::git(&bare, &["branch", "old", "main"]);
    let from = dir.join("api/old");
    add_worktree(&bare, &from, "old").unwrap();
    std::fs::write(from.join("README.md"), "dirty\n").unwrap();
    std::fs::write(from.join("staged.txt"), "staged\n").unwrap();
    crate::test_support::git(&from, &["add", "staged.txt"]);
    std::fs::write(from.join("untracked.txt"), "untracked\n").unwrap();

    let to = dir.join("api/new");
    move_worktree(&bare, &from, &to).unwrap();

    let status = std::process::Command::new("git")
        .args(["-C", to.as_str(), "status", "--porcelain"])
        .output()
        .unwrap();
    let status = String::from_utf8_lossy(&status.stdout);
    assert!(status.contains("README.md"), "dirty edit lost: {status}");
    assert!(
        status.contains("A  staged.txt"),
        "staged file lost: {status}"
    );
    assert!(
        status.contains("?? untracked.txt"),
        "untracked file lost: {status}"
    );
}

// -- conditional remote branch create/delete ----------------------------------
//
// `feature rename`'s remote compare-and-swap: publish the new branch only if
// absent, delete the old branch only if it is still at the captured tip.

#[test]
fn publish_remote_branch_creates_the_branch_at_the_given_object() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    crate::test_support::git(&origin, &["config", "receive.denyCurrentBranch", "ignore"]);
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    let at = ref_value(&bare, "refs/heads/main").unwrap();

    publish_remote_branch(&bare, origin.as_str(), "new", &at).unwrap();

    assert_eq!(
        remote_branch_tip(&bare, origin.as_str(), "new").unwrap(),
        Some(at.clone())
    );
    assert_eq!(
        ref_value(&bare, "refs/remotes/origin/new"),
        Some(at),
        "the publish landed but left no tracking-ref record of itself"
    );
}

#[test]
fn publish_remote_branch_over_an_existing_branch_is_refused() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    crate::test_support::git(&origin, &["config", "receive.denyCurrentBranch", "ignore"]);
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    let at = ref_value(&bare, "refs/heads/main").unwrap();
    publish_remote_branch(&bare, origin.as_str(), "new", &at).unwrap();
    // A different object under the same name — publishing the exact object
    // already there is a legitimate no-op push, not a conflict, so this must
    // name a genuinely different commit to prove the refusal.
    crate::test_support::git(&bare, &["update-ref", "refs/heads/other-tmp", &at]);
    let worktree = dir.join("api/other-tmp");
    add_worktree(&bare, &worktree, "other-tmp").unwrap();
    crate::test_support::git(&worktree, &["commit", "--allow-empty", "-m", "other"]);
    let other = ref_value(&bare, "refs/heads/other-tmp").unwrap();

    let error = publish_remote_branch(&bare, origin.as_str(), "new", &other)
        .expect_err("the branch is already published at a different object");

    assert!(matches!(error, Error::Refused { .. }));
}

#[test]
fn delete_remote_branch_at_the_expected_tip_removes_it_and_its_tracking_ref() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    crate::test_support::git(&origin, &["config", "receive.denyCurrentBranch", "ignore"]);
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    let at = ref_value(&bare, "refs/heads/main").unwrap();
    publish_remote_branch(&bare, origin.as_str(), "old", &at).unwrap();

    delete_remote_branch(&bare, origin.as_str(), "old", &at).unwrap();

    assert_eq!(
        remote_branch_tip(&bare, origin.as_str(), "old").unwrap(),
        None
    );
    assert!(!ref_exists(&bare, "refs/remotes/origin/old"));
}

/// The race guard: a tip captured at preflight that no longer matches the
/// remote must refuse rather than delete whatever is there now.
#[test]
fn delete_remote_branch_at_a_stale_tip_is_refused() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    crate::test_support::git(&origin, &["config", "receive.denyCurrentBranch", "ignore"]);
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    let at = ref_value(&bare, "refs/heads/main").unwrap();
    publish_remote_branch(&bare, origin.as_str(), "old", &at).unwrap();
    let stale = at;
    // The remote branch moves after the tip was captured.
    let worktree = dir.join("api/old");
    add_worktree(&bare, &worktree, "old").unwrap();
    std::fs::write(worktree.join("README.md"), "moved\n").unwrap();
    crate::test_support::git(&worktree, &["commit", "-am", "moved"]);
    push(&bare, origin.as_str(), "old", "refs/heads/old").unwrap();

    let error = delete_remote_branch(&bare, origin.as_str(), "old", &stale)
        .expect_err("the remote tip moved since it was captured");

    assert!(matches!(error, Error::Refused { .. }));
    assert!(
        remote_branch_tip(&bare, origin.as_str(), "old")
            .unwrap()
            .is_some(),
        "the stale delete must not have removed the branch"
    );
}

// -- push replacing the remote branch, with a named lease -----------------------

/// A bare with `feat` pushed to `origin`, then rewritten locally — the shape
/// `ivar feature rebase` leaves after a delivery. Returns the pushed tip.
fn pushed_then_rewritten(dir: &Utf8Path) -> (Utf8PathBuf, Utf8PathBuf, String) {
    let origin = seeded_repo(&dir.join("origin"), "main");
    crate::test_support::git(&origin, &["config", "receive.denyCurrentBranch", "ignore"]);
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    crate::test_support::git(&bare, &["branch", "feat", "main"]);
    let worktree = dir.join("api/feat");
    add_worktree(&bare, &worktree, "feat").unwrap();
    std::fs::write(worktree.join("work.md"), "work\n").unwrap();
    crate::test_support::git(&worktree, &["add", "work.md"]);
    crate::test_support::git(&worktree, &["commit", "-m", "work"]);
    push(&bare, origin.as_str(), "feat", "refs/heads/feat").unwrap();
    let pushed = ref_value(&bare, "refs/heads/feat").unwrap();
    crate::test_support::git(&worktree, &["commit", "--amend", "-m", "work, rewritten"]);
    (origin, bare, pushed)
}

#[test]
fn push_with_lease_replaces_a_remote_branch_that_is_at_the_expected_tip() {
    let (_guard, dir) = utf8_temp_dir();
    let (origin, bare, pushed) = pushed_then_rewritten(&dir);
    let rewritten = ref_value(&bare, "refs/heads/feat").unwrap();
    assert!(push(&bare, origin.as_str(), "feat", "refs/heads/feat").is_err());

    push_with_lease(&bare, origin.as_str(), "feat", "refs/heads/feat", &pushed).unwrap();

    assert_eq!(
        remote_branch_tip(&bare, origin.as_str(), "feat").unwrap(),
        Some(rewritten.clone())
    );
    assert_eq!(
        ref_value(&bare, "refs/remotes/origin/feat"),
        Some(rewritten),
        "the replacing push left no tracking-ref record of itself"
    );
}

#[test]
fn push_with_lease_is_refused_when_the_remote_is_not_at_the_expected_tip() {
    let (_guard, dir) = utf8_temp_dir();
    let (origin, bare, pushed) = pushed_then_rewritten(&dir);
    // A commit ivar never pushed lands on the remote branch.
    crate::test_support::git(&origin, &["checkout", "feat"]);
    std::fs::write(origin.join("stranger.md"), "stranger\n").unwrap();
    crate::test_support::git(&origin, &["add", "stranger.md"]);
    crate::test_support::git(&origin, &["commit", "-m", "stranger"]);
    let stranger = ref_value(&origin.join(".git"), "refs/heads/feat").unwrap();
    // Even a fetch that makes the tracking ref vouch for the stranger commit
    // must not move the lease: it names the tip it expects.
    crate::test_support::git(
        &bare,
        &["fetch", origin.as_str(), "feat:refs/remotes/origin/feat"],
    );

    let error = push_with_lease(&bare, origin.as_str(), "feat", "refs/heads/feat", &pushed)
        .expect_err("the remote branch carries a commit ivar never pushed");

    assert!(matches!(error, Error::Refused { .. }));
    assert_eq!(
        remote_branch_tip(&bare, origin.as_str(), "feat").unwrap(),
        Some(stranger),
        "the refused push must leave the remote branch alone"
    );
}

#[test]
fn push_with_lease_on_a_prefixed_bare_leases_the_prefixed_ref() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = hall_origin_with_two_repos(&dir);
    let bare = dir.join("notes.bare");
    clone_bare_prefixed(origin.as_str(), &bare, "repos/notes/").unwrap();
    let origin_git = origin.join(".git");
    crate::test_support::git(&bare, &["branch", "feat", "main"]);
    let worktree = dir.join("notes/feat");
    add_worktree(&bare, &worktree, "feat").unwrap();
    std::fs::write(worktree.join("work.md"), "work\n").unwrap();
    crate::test_support::git(&worktree, &["add", "work.md"]);
    crate::test_support::git(&worktree, &["commit", "-m", "work"]);
    push(&bare, origin.as_str(), "feat", "refs/heads/feat").unwrap();
    let pushed = ref_value(&origin_git, "refs/heads/repos/notes/feat").unwrap();
    crate::test_support::git(&worktree, &["commit", "--amend", "-m", "work, rewritten"]);
    let rewritten = ref_value(&bare, "refs/heads/feat").unwrap();

    push_with_lease(&bare, origin.as_str(), "feat", "refs/heads/feat", &pushed).unwrap();

    assert_eq!(
        ref_value(&origin_git, "refs/heads/repos/notes/feat"),
        Some(rewritten)
    );
    assert!(!ref_exists(&origin_git, "refs/heads/feat"));
}

// -- remote-tracking refs -----------------------------------------------------
//
// `git clone --bare` writes no `remote.origin.fetch`, so nothing ever lands in
// `refs/remotes/origin/*`. Everything that reads a tracking ref then breaks in
// a hall and nowhere else: `git push --force-with-lease` refuses with "stale
// info", and `branch@{upstream}` does not resolve.

#[test]
fn clone_bare_configures_the_remote_tracking_refspec() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");

    clone_bare(origin.as_str(), &bare).unwrap();

    assert_eq!(
        config_value(&bare, "remote.origin.fetch"),
        Some("+refs/heads/*:refs/remotes/origin/*".to_owned())
    );
}

#[test]
fn a_bare_clone_carries_remote_tracking_refs() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");

    clone_bare(origin.as_str(), &bare).unwrap();

    assert!(
        ref_exists(&bare, "refs/remotes/origin/main"),
        "no tracking ref: --force-with-lease has nothing to lease against"
    );
    // The bare's own branches are still where a worktree expects them.
    assert!(ref_exists(&bare, "refs/heads/main"));
}

/// The layout ivar actually ships: a worktree off a bare clone, pushing back
/// with a lease. This is the regression the refspec exists for.
#[test]
fn force_with_lease_from_a_worktree_is_not_stale() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    // A push needs a remote that is not checked out anywhere.
    crate::test_support::git(&origin, &["config", "receive.denyCurrentBranch", "ignore"]);
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    let worktree = dir.join("api/main");
    add_worktree(&bare, &worktree, "main").unwrap();
    std::fs::write(worktree.join("README.md"), "changed\n").unwrap();
    crate::test_support::git(&worktree, &["commit", "-am", "change"]);

    fetch(&bare).unwrap();
    let pushed = std::process::Command::new("git")
        .args(["push", "--force-with-lease", "origin", "main"])
        .current_dir(&worktree)
        .output()
        .unwrap();

    assert!(
        pushed.status.success(),
        "push refused: {}",
        String::from_utf8_lossy(&pushed.stderr)
    );
}

/// A push goes to a URL, which git records nothing about — so the push
/// records it itself. The tracking ref is then what ivar last sent, which is
/// exactly what a lease wants to know.
#[test]
fn a_push_records_what_it_sent_in_the_tracking_ref() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    crate::test_support::git(&bare, &["branch", "feat/x", "main"]);
    let worktree = dir.join("api/feat-x");
    add_worktree(&bare, &worktree, "feat/x").unwrap();
    std::fs::write(worktree.join("work.md"), "work\n").unwrap();
    crate::test_support::git(&worktree, &["add", "work.md"]);
    crate::test_support::git(&worktree, &["commit", "-m", "work"]);

    push(&bare, origin.as_str(), "feat/x", "refs/heads/feat/x").unwrap();

    assert_eq!(
        ref_value(&bare, "refs/remotes/origin/feat/x"),
        ref_value(&bare, "refs/heads/feat/x"),
        "the push landed but left no record of itself"
    );
}

/// The regression the recording exists for. `deliver` pushes from the bare by
/// URL; the human then rewrites the commit in their worktree and leases the
/// force-push. Nothing fetches in between — nothing ever does — so the lease
/// has only what the push recorded to check against.
#[test]
fn force_with_lease_after_a_push_by_url_is_not_stale() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    crate::test_support::git(&origin, &["config", "receive.denyCurrentBranch", "ignore"]);
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    let worktree = dir.join("api/main");
    add_worktree(&bare, &worktree, "main").unwrap();
    std::fs::write(worktree.join("README.md"), "changed\n").unwrap();
    crate::test_support::git(&worktree, &["commit", "-am", "change"]);

    push(&bare, origin.as_str(), "main", "refs/heads/main").unwrap();
    crate::test_support::git(&worktree, &["commit", "--amend", "-m", "changed again"]);

    let pushed = std::process::Command::new("git")
        .args(["push", "--force-with-lease", "origin", "main"])
        .current_dir(&worktree)
        .output()
        .unwrap();

    assert!(
        pushed.status.success(),
        "push refused: {}",
        String::from_utf8_lossy(&pushed.stderr)
    );
}

/// A push aimed somewhere other than origin says nothing about origin, so it
/// records nothing. Guessing here would put a commit the remote does not have
/// behind a ref that claims it does.
#[test]
fn a_push_to_a_url_that_is_not_origin_records_nothing() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let elsewhere = seeded_repo(&dir.join("elsewhere"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    crate::test_support::git(&bare, &["branch", "feat/x", "main"]);

    push(&bare, elsewhere.as_str(), "feat/x", "refs/heads/feat/x").unwrap();

    assert!(!ref_exists(&bare, "refs/remotes/origin/feat/x"));
}

/// Halls cloned before the refspec existed must be repairable in place —
/// re-cloning is not an option once feature branches live in the bare.
#[test]
fn ensure_remote_tracking_repairs_a_bare_cloned_without_the_refspec() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();
    // Put the bare back the way an older ivar left it.
    crate::test_support::git(&bare, &["config", "--unset", "remote.origin.fetch"]);
    assert_eq!(config_value(&bare, "remote.origin.fetch"), None);

    ensure_remote_tracking(&bare).unwrap();

    assert_eq!(
        config_value(&bare, "remote.origin.fetch"),
        Some("+refs/heads/*:refs/remotes/origin/*".to_owned())
    );
    fetch(&bare).unwrap();
    assert!(ref_exists(&bare, "refs/remotes/origin/main"));
}

#[test]
fn ensure_remote_tracking_is_idempotent_and_leaves_one_refspec() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    clone_bare(origin.as_str(), &bare).unwrap();

    ensure_remote_tracking(&bare).unwrap();
    ensure_remote_tracking(&bare).unwrap();

    let all = std::process::Command::new("git")
        .args(["--git-dir", bare.as_str()])
        .args(["config", "--get-all", "remote.origin.fetch"])
        .output()
        .unwrap();
    let lines = String::from_utf8_lossy(&all.stdout);
    assert_eq!(
        lines.lines().count(),
        1,
        "a repeated sync must not stack refspecs: {lines}"
    );
}

fn config_value(git_dir: &Utf8Path, key: &str) -> Option<String> {
    let output = std::process::Command::new("git")
        .args(["--git-dir", git_dir.as_str()])
        .args(["config", "--get", key])
        .output()
        .unwrap();
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// The commit a ref points at, or `None` when the ref is not there.
fn ref_value(git_dir: &Utf8Path, refname: &str) -> Option<String> {
    let output = std::process::Command::new("git")
        .args(["--git-dir", git_dir.as_str()])
        .args(["rev-parse", "--verify", "--quiet", refname])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (output.status.success() && !stdout.is_empty()).then_some(stdout)
}

fn ref_exists(git_dir: &Utf8Path, refname: &str) -> bool {
    std::process::Command::new("git")
        .args(["--git-dir", git_dir.as_str()])
        .args(["show-ref", "--verify", "--quiet", refname])
        .status()
        .unwrap()
        .success()
}

fn hall_origin_with_two_repos(dir: &Utf8Path) -> Utf8PathBuf {
    let origin = seeded_repo(&dir.join("hall"), "main");
    crate::test_support::git(&origin, &["branch", "repos/notes/main"]);
    crate::test_support::git(&origin, &["branch", "unrelated"]);
    origin
}

#[test]
fn a_prefixed_clone_holds_only_its_namespace_as_plain_branches() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = hall_origin_with_two_repos(&dir);
    let bare = dir.join("notes.bare");

    clone_bare_prefixed(origin.as_str(), &bare, "repos/notes/").unwrap();

    assert!(ref_exists(&bare, "refs/heads/main"));
    assert!(!ref_exists(&bare, "refs/heads/unrelated"));
    assert!(!ref_exists(&bare, "refs/heads/repos/notes/main"));
    assert_eq!(
        config_value(&bare, REF_PREFIX_KEY).as_deref(),
        Some("repos/notes/")
    );
    assert_eq!(
        config_value(&bare, "remote.origin.fetch").as_deref(),
        Some("+refs/heads/repos/notes/*:refs/remotes/origin/*")
    );
}

#[test]
fn remote_ops_on_a_prefixed_bare_land_under_the_prefix() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = hall_origin_with_two_repos(&dir);
    let bare = dir.join("notes.bare");
    clone_bare_prefixed(origin.as_str(), &bare, "repos/notes/").unwrap();
    let origin_git = origin.join(".git");

    push(&bare, origin.as_str(), "main", "refs/heads/feat").unwrap();
    assert!(ref_exists(&origin_git, "refs/heads/repos/notes/feat"));
    assert!(!ref_exists(&origin_git, "refs/heads/feat"));

    let tip = remote_branch_tip(&bare, origin.as_str(), "feat").unwrap();
    assert_eq!(tip, ref_value(&origin_git, "refs/heads/repos/notes/feat"));

    delete_remote_branch(&bare, origin.as_str(), "feat", tip.as_deref().unwrap()).unwrap();
    assert!(!ref_exists(&origin_git, "refs/heads/repos/notes/feat"));

    ensure_remote_tracking(&bare).unwrap();
    assert_eq!(
        config_value(&bare, "remote.origin.fetch").as_deref(),
        Some("+refs/heads/repos/notes/*:refs/remotes/origin/*")
    );
}

#[test]
fn clone_bare_prefixed_cleans_up_destination_on_failure() {
    let (_guard, dir) = utf8_temp_dir();
    let invalid_url = dir.join("nonexistent_origin");
    let bare = dir.join("notes.bare");

    assert!(!fs::exists(&bare).unwrap());
    let err = clone_bare_prefixed(invalid_url.as_str(), &bare, "repos/notes/").unwrap_err();
    assert!(matches!(err, Error::Refused { .. }));
    let failure = crate::error::Failure::from(err);
    assert_eq!(failure.fix_actions[0].command, None, "its folder is gone");
    assert!(!failure.what.contains(bare.as_str()), "{}", failure.what);
    assert!(
        !fs::exists(&bare).unwrap(),
        "partial bare repository was cleaned up"
    );
}

#[test]
fn parses_bare_branch_and_detached_entries() {
    let porcelain = "worktree /h/.bare\nbare\n\n\
        worktree /h/main\nHEAD aaa\nbranch refs/heads/main\n\n\
        worktree /h/persisted-parts-guard\nHEAD bbb\nbranch refs/heads/fix/persisted-parts-guard\n\n\
        worktree /h/candidate\nHEAD ccc\ndetached\n";
    let entries = parse_worktree_list(porcelain);
    assert_eq!(entries.len(), 4);
    assert_eq!(entries[0].branch, None);
    assert_eq!(entries[1].branch.as_deref(), Some("main"));
    assert_eq!(
        entries[2].path,
        Utf8PathBuf::from("/h/persisted-parts-guard")
    );
    assert_eq!(
        entries[2].branch.as_deref(),
        Some("fix/persisted-parts-guard")
    );
    assert_eq!(entries[3].branch, None);
}

#[test]
fn parses_locked_and_prunable_entries_with_reasons() {
    let porcelain = "worktree /h/locked\nHEAD aaa\nbranch refs/heads/locked\nlocked on a usb stick\n\n\
        worktree /h/gone\nHEAD bbb\nbranch refs/heads/gone\nprunable gitdir file points to non-existent location\n\n";
    let entries = parse_worktree_list(porcelain);
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].branch.as_deref(), Some("locked"));
    assert!(!entries[0].prunable);
    assert_eq!(entries[1].branch.as_deref(), Some("gone"));
    assert!(entries[1].prunable);
}

#[test]
fn parses_detached_entries_apart_from_the_bare_entry() {
    let porcelain = "worktree /h/.bare\nbare\n\n\
        worktree /h/candidate\nHEAD ccc\ndetached\nprunable gitdir file points to non-existent location\n\n";
    let entries = parse_worktree_list(porcelain);
    assert_eq!(entries.len(), 2);
    assert!(!entries[0].detached);
    assert!(entries[1].detached);
    assert!(entries[1].prunable);
    assert_eq!(entries[1].branch, None);
}

// -- run_with_deadline ---------------------------------------------------------

#[test]
fn a_command_that_outlives_its_deadline_is_killed_and_refused_with_a_timeout() {
    let started = std::time::Instant::now();

    let error = run_with_deadline(
        &proc::Command::new("sleep").arg("30"),
        std::time::Duration::from_secs(1),
    )
    .expect_err("sleep outlives a one second deadline");

    assert!(started.elapsed() < std::time::Duration::from_secs(20));
    match error {
        Error::Refused { detail, .. } => assert!(detail.contains("timed out"), "{detail}"),
        other => panic!("expected Refused, got {other:?}"),
    }
}

#[test]
fn a_failing_command_is_refused_with_what_it_wrote_to_either_stream() {
    let error = run_with_deadline(
        &proc::Command::new("sh")
            .arg("-c")
            .arg("echo to-stdout; echo to-stderr >&2; exit 3"),
        std::time::Duration::from_secs(10),
    )
    .expect_err("exit 3");

    match error {
        Error::Refused { detail, .. } => {
            assert!(
                detail.contains("to-stdout") && detail.contains("to-stderr"),
                "{detail}"
            );
        }
        other => panic!("expected Refused, got {other:?}"),
    }
}

#[test]
fn a_command_that_finishes_in_time_returns_its_output() {
    let out = run_with_deadline(
        &proc::Command::new("echo").arg("hello"),
        std::time::Duration::from_secs(10),
    )
    .unwrap();

    assert_eq!(out, "hello");
}

#[cfg(target_os = "linux")]
#[test]
fn a_group_deadline_stops_fetch_descendants() {
    let (_guard, dir) = crate::test_support::utf8_temp_dir();
    let pidfile = dir.join("fetch-child.pid");
    let started = std::time::Instant::now();
    let error = run_with_deadline_group(
        &proc::Command::new("sh").args([
            "-c",
            &format!("sleep 60 & echo $! > {pidfile}; exec sleep 60"),
        ]),
        std::time::Duration::from_secs(1),
    )
    .expect_err("fetch exceeds its deadline");
    assert!(started.elapsed() < std::time::Duration::from_secs(8));
    assert!(
        matches!(error, Error::Refused { detail, .. } if detail.contains("timed out after 1s"))
    );
    let pid = std::fs::read_to_string(pidfile).unwrap();
    assert!(
        crate::test_support::process_is_gone(pid.trim()),
        "child {pid} survived"
    );
}

#[test]
fn a_commit_a_hook_refuses_names_the_hook_and_says_to_satisfy_it() {
    let (_guard, dir) = utf8_temp_dir();
    let repo = seeded_repo(&dir.join("repo"), "main");
    // git looks for an identity before it runs a hook.
    crate::test_support::git(&repo, &["config", "user.name", "Test"]);
    crate::test_support::git(&repo, &["config", "user.email", "test@example.invalid"]);
    crate::test_support::write_executable(
        &repo.join(".git/hooks/pre-commit"),
        "#!/bin/sh\nexit 1\n",
    );
    std::fs::write(repo.join("new.txt"), "new\n").unwrap();

    let error = commit_paths(&repo, &[Utf8PathBuf::from("new.txt")], "Add a file")
        .expect_err("the hook says no");

    match &error {
        Error::Refused { hook, .. } => assert_eq!(hook.as_deref(), Some("pre-commit")),
        other => panic!("expected Refused, got {other:?}"),
    }
    let failure = crate::error::Failure::from(error);
    let fix = &failure.fix_actions[0];
    assert_eq!(fix.code, "git.satisfy_hook");
    assert!(
        fix.what.contains(repo.join(".git/hooks").as_str()),
        "{}",
        fix.what
    );
}

/// A repository with an identity and an executable `hook` that always refuses.
fn repo_with_a_refusing_hook(dir: &Utf8Path, hook: &str) -> Utf8PathBuf {
    let repo = seeded_repo(&dir.join("repo"), "main");
    crate::test_support::git(&repo, &["config", "user.name", "Test"]);
    crate::test_support::git(&repo, &["config", "user.email", "test@example.invalid"]);
    crate::test_support::write_executable(
        &repo.join(".git/hooks").join(hook),
        "#!/bin/sh\nexit 1\n",
    );
    repo
}

fn hook_named_by(error: &Error) -> Option<&str> {
    match error {
        Error::Refused { hook, .. } => hook.as_deref(),
        other => panic!("expected Refused, got {other:?}"),
    }
}

#[test]
fn a_commit_that_skips_verification_does_not_name_a_skipped_hook() {
    let (_guard, dir) = utf8_temp_dir();
    let repo = repo_with_a_refusing_hook(&dir, "pre-commit");
    crate::test_support::git(&repo, &["branch", "child"]);

    // The child has nothing new, so the squash has nothing to commit.
    let error = squash_merge(&repo, "child", "Squash").expect_err("nothing to commit");

    assert_eq!(hook_named_by(&error), None);
}

/// `main` and `child` each add `path`, with different content.
fn diverge(repo: &Utf8Path, path: &str) {
    crate::test_support::git(repo, &["switch", "-c", "child"]);
    std::fs::write(repo.join(path), "child\n").unwrap();
    crate::test_support::git(repo, &["add", path]);
    crate::test_support::git(repo, &["commit", "--no-verify", "-m", "child"]);
    crate::test_support::git(repo, &["switch", "main"]);
    std::fs::write(repo.join(path), "main\n").unwrap();
    crate::test_support::git(repo, &["add", path]);
    crate::test_support::git(repo, &["commit", "--no-verify", "-m", "main"]);
}

#[rstest::rstest]
#[case::fast_forward(|repo: &Utf8Path| fast_forward_to(repo, "child"))]
#[case::squash(|repo: &Utf8Path| squash_merge(repo, "child", "Squash"))]
#[case::conflict(|repo: &Utf8Path| merge_no_ff(repo, "child", "Merge"))]
fn a_merge_that_reaches_no_hook_names_none(#[case] merge: fn(&Utf8Path) -> Result<(), Error>) {
    let (_guard, dir) = utf8_temp_dir();
    let repo = repo_with_a_refusing_hook(&dir, "commit-msg");
    diverge(&repo, "both.txt");

    let error = merge(&repo).expect_err("the branches conflict");

    assert_eq!(hook_named_by(&error), None);
}
