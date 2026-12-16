#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::git::{Operation, SkipReason, TargetState, exec};
use crate::test_support::{empty_repo, git, seeded_repo, utf8_temp_dir};

#[test]
fn target_state_recognises_a_worktree_repo_and_a_bare_one() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    exec::clone_bare(origin.as_str(), &bare).unwrap();

    assert_eq!(target_state(&origin).unwrap(), TargetState::Repository);
    assert_eq!(target_state(&bare).unwrap(), TargetState::Repository);
}

/// The distinction the three states exist for: a partial clone is not the
/// same as a clean slate, and only one of them is safe to clone into.
#[test]
fn target_state_tells_a_missing_path_from_one_holding_something_else() {
    let (_guard, dir) = utf8_temp_dir();

    assert_eq!(target_state(&dir).unwrap(), TargetState::Occupied);
    assert_eq!(
        target_state(&dir.join("does-not-exist")).unwrap(),
        TargetState::Absent
    );
}

#[test]
fn head_branch_strips_the_refs_heads_prefix() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "trunk");
    let bare = dir.join("api.bare");
    exec::clone_bare(origin.as_str(), &bare).unwrap();

    assert_eq!(head_branch(&bare).unwrap(), "trunk");
}

/// A bare clone of a repository with no commits is how a hall picks up a
/// repo created moments ago. Resolving `HEAD` would fail there with
/// "reference not found", which names the wrong problem — the branch is
/// known, it just has nothing on it yet.
#[test]
fn head_branch_answers_for_a_repository_with_no_commits() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = empty_repo(&dir.join("origin"), "main");

    assert_eq!(head_branch(&origin).unwrap(), "main");
}

#[test]
fn head_branch_on_something_that_is_not_a_repository_says_so() {
    let (_guard, dir) = utf8_temp_dir();

    let error = head_branch(&dir).expect_err("not a repository");

    match error {
        Error::NotARepository { path, detail } => {
            assert_eq!(path, dir);
            assert!(!detail.is_empty(), "libgit2 said nothing about why");
        }
        other => panic!("expected NotARepository, got {other:?}"),
    }
}

#[test]
fn worktree_git_dir_of_a_plain_repository_is_its_dot_git() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");

    let git_dir = worktree_git_dir(&origin).unwrap();

    assert!(git_dir.ends_with(".git/"), "was: {git_dir}");
}

#[test]
fn worktree_git_dir_of_a_linked_worktree_is_under_the_bare_repository() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let bare = dir.join("api.bare");
    exec::clone_bare(origin.as_str(), &bare).unwrap();
    let worktree = dir.join("api/main");
    exec::add_worktree(&bare, &worktree, "main").unwrap();

    let git_dir = worktree_git_dir(&worktree).unwrap();

    // libgit2 hands back a resolved path. On macOS a `TempDir` lives under
    // `/var/...`, whose real name is `/private/var/...`, so the comparison
    // has to be against the resolved form of the bare repository too — the
    // same trap `test_support::canonical_temp_dir` exists for.
    let bare = bare.canonicalize_utf8().unwrap();
    assert!(git_dir.starts_with(&bare), "{git_dir} is not under {bare}");
    assert!(git_dir.as_str().contains("worktrees"), "was: {git_dir}");
}

// -- repo_state --------------------------------------------------------------

#[test]
fn repo_state_of_a_branch_with_no_upstream_is_ready_with_nothing_ahead() {
    let (_guard, dir) = utf8_temp_dir();
    let repo = seeded_repo(&dir.join("repo"), "main");

    let state = repo_state(&repo).unwrap();

    assert!(state.is_repository);
    assert_eq!(state.branch.as_deref(), Some("main"));
    assert_eq!(state.upstream, None);
    assert_eq!((state.ahead, state.behind), (0, 0));
    assert_eq!(state.operation, None);
    assert_eq!(state.skip_reason(), None);
}

#[test]
fn repo_state_counts_commits_against_the_tracking_ref_and_names_the_upstream() {
    let (_guard, dir) = utf8_temp_dir();
    let origin = seeded_repo(&dir.join("origin"), "main");
    let clone = dir.join("clone");
    git(&dir, &["clone", origin.as_str(), clone.as_str()]);
    std::fs::write(clone.join("a.md"), "a\n").unwrap();
    git(&clone, &["add", "a.md"]);
    git(&clone, &["commit", "-m", "ahead"]);

    let state = repo_state(&clone).unwrap();

    let upstream = state.upstream.clone().expect("a clone tracks its origin");
    assert_eq!(upstream.remote, "origin");
    assert_eq!(upstream.branch_ref, "refs/heads/main");
    assert_eq!(upstream.name, "origin/main");
    assert_eq!((state.ahead, state.behind), (1, 0));
    assert!(!state.diverged());
}

#[test]
fn repo_state_counts_everything_ahead_when_the_tracking_ref_does_not_exist_yet() {
    let (_guard, dir) = utf8_temp_dir();
    let repo = seeded_repo(&dir.join("repo"), "main");
    git(
        &repo,
        &["remote", "add", "origin", dir.join("nowhere").as_str()],
    );
    git(&repo, &["config", "branch.main.remote", "origin"]);
    git(&repo, &["config", "branch.main.merge", "refs/heads/main"]);

    let state = repo_state(&repo).unwrap();

    assert_eq!(state.upstream.unwrap().name, "origin/main");
    assert_eq!((state.ahead, state.behind), (1, 0));
}

#[test]
fn repo_state_of_a_detached_head_has_no_branch_and_says_why_not_to_commit() {
    let (_guard, dir) = utf8_temp_dir();
    let repo = seeded_repo(&dir.join("repo"), "main");
    git(&repo, &["checkout", "--detach"]);

    let state = repo_state(&repo).unwrap();

    assert_eq!(state.branch, None);
    assert_eq!(state.skip_reason(), Some(SkipReason::DetachedHead));
}

#[test]
fn operation_in_progress_sees_a_merge_a_cherry_pick_and_a_rebase() {
    let (_guard, dir) = utf8_temp_dir();
    let repo = seeded_repo(&dir.join("repo"), "main");
    assert_eq!(operation_in_progress(&repo), None);
    let git_dir = worktree_git_dir(&repo).unwrap();

    std::fs::write(git_dir.join("MERGE_HEAD"), "x\n").unwrap();
    assert_eq!(operation_in_progress(&repo), Some(Operation::Merge));
    std::fs::remove_file(git_dir.join("MERGE_HEAD")).unwrap();

    std::fs::write(git_dir.join("CHERRY_PICK_HEAD"), "x\n").unwrap();
    assert_eq!(operation_in_progress(&repo), Some(Operation::CherryPick));
    std::fs::remove_file(git_dir.join("CHERRY_PICK_HEAD")).unwrap();

    std::fs::create_dir(git_dir.join("rebase-merge")).unwrap();
    assert_eq!(operation_in_progress(&repo), Some(Operation::Rebase));
}
