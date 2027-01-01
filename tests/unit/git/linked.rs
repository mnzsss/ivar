#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::process::Command;

use super::*;
use crate::infra::fs;
use crate::test_support::canonical_temp_dir;

fn git(dir: &camino::Utf8Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

#[test]
fn a_plain_folder_becomes_a_linked_repository_and_keeps_its_files() {
    let (_guard, temp) = canonical_temp_dir();
    let repo = temp.join("repo");
    fs::ensure_dir(&repo).unwrap();
    fs::write_text(&repo.join("mine"), "mine").unwrap();
    assert!(!is_repository(&repo).unwrap());
    assert_eq!(origin(&repo).unwrap(), None);
    link(&repo, "backup.git").unwrap();
    assert_eq!(origin(&repo).unwrap().as_deref(), Some("backup.git"));
    assert_eq!(
        fs::read_text(&repo.join("mine")).unwrap().as_deref(),
        Some("mine")
    );
    assert_eq!(git(&repo, &["branch", "--show-current"]), "main");
}

#[test]
fn what_programs_leave_behind_is_never_committed() {
    let (_guard, temp) = canonical_temp_dir();
    let repo = temp.join("repo");
    fs::ensure_dir(&repo.join(".git/info")).unwrap();
    fs::write_text(&repo.join(".git/info/exclude"), "mine").unwrap();
    fs::write_text(&repo.join("mine"), "x").unwrap();
    fs::write_text(&repo.join(".DS_Store"), "x").unwrap();
    fs::ensure_dir(&repo.join("__pycache__")).unwrap();
    fs::write_text(&repo.join("__pycache__/x"), "x").unwrap();
    link(&repo, "backup.git").unwrap();
    git(&repo, &["add", "--all"]);
    let staged = git(&repo, &["diff", "--cached", "--name-only"]);
    assert!(staged.is_empty());
}

#[test]
fn a_repository_around_the_folder_is_left_alone() {
    let (_guard, temp) = canonical_temp_dir();
    git(&temp, &["init", "--quiet"]);
    git(&temp, &["remote", "add", "origin", "outside.git"]);
    let repo = temp.join("nested");
    fs::ensure_dir(&repo).unwrap();
    assert_eq!(origin(&repo).unwrap(), None);
    link(&repo, "inside.git").unwrap();
    assert_eq!(origin(&repo).unwrap().as_deref(), Some("inside.git"));
    assert_eq!(git(&temp, &["remote", "get-url", "origin"]), "outside.git");
}

#[test]
fn linking_finishes_what_an_interruption_left() {
    let (_guard, temp) = canonical_temp_dir();
    for (index, state) in ["empty", "ready", "no-info", "no-helper"]
        .iter()
        .enumerate()
    {
        let repo = temp.join(format!("repo-{index}"));
        fs::ensure_dir(&repo).unwrap();
        match *state {
            "empty" => fs::ensure_dir(&repo.join(".git")).unwrap(),
            _ => {
                git(&repo, &["init", "--quiet"]);
            }
        };
        if *state == "no-info" {
            fs::remove_path(&repo.join(".git/info")).unwrap();
        }
        if *state == "no-helper" {
            git(
                &repo,
                &[
                    "remote",
                    "add",
                    "origin",
                    "https://github.com/ana/skills.git",
                ],
            );
        }
        link(&repo, "https://github.com/ana/skills.git").unwrap();
        assert_eq!(
            origin(&repo).unwrap().as_deref(),
            Some("https://github.com/ana/skills.git")
        );
        assert_eq!(
            git(&repo, &["config", "--local", "--get", "credential.helper"]),
            "!ivar git-credential"
        );
        let excludes = fs::read_text(&repo.join(".git/info/exclude"))
            .unwrap()
            .unwrap();
        assert!(excludes.contains(".DS_Store"));
        assert!(excludes.contains("__pycache__"));
    }
}

#[test]
fn a_credential_helper_somebody_chose_stays() {
    let (_guard, temp) = canonical_temp_dir();
    git(&temp, &["init", "--quiet"]);
    git(
        &temp,
        &["config", "--local", "credential.helper", "my-helper"],
    );
    link(&temp, "https://github.com/ana/skills.git").unwrap();
    assert_eq!(
        git(&temp, &["config", "--local", "--get", "credential.helper"]),
        "my-helper"
    );
}

#[test]
fn a_broken_configuration_is_an_error_and_not_an_unlinked_folder() {
    let (_guard, temp) = canonical_temp_dir();
    link(&temp, "backup.git").unwrap();
    fs::write_text(&temp.join(".git/config"), "[broken\n").unwrap();
    let error = origin(&temp).unwrap_err().to_string();
    assert!(error.contains("config"));
    assert!(error.contains("failed"));
}

fn repo(dir: &camino::Utf8Path) {
    fs::ensure_dir(dir).unwrap();
    git(dir, &["init", "--quiet"]);
    git(dir, &["config", "user.name", "Test"]);
    git(dir, &["config", "user.email", "test@example.invalid"]);
    git(dir, &["config", "commit.gpgsign", "false"]);
}

fn commit_file(dir: &camino::Utf8Path, name: &str, text: &str) {
    if let Some(parent) = dir.join(name).parent() {
        fs::ensure_dir(parent).unwrap();
    }
    fs::write_text(&dir.join(name), text).unwrap();
    git(dir, &["add", "--all"]);
    git(dir, &["commit", "--quiet", "-m", "change"]);
}

fn bare(dir: &camino::Utf8Path) {
    git(
        dir.parent().unwrap(),
        &["init", "--bare", "--quiet", dir.file_name().unwrap()],
    );
}

#[test]
fn an_empty_remote_gets_the_first_push_on_main() {
    let (_guard, temp) = canonical_temp_dir();
    let remote = temp.join("remote.git");
    bare(&remote);
    git(&remote, &["symbolic-ref", "HEAD", "refs/heads/old"]);
    let local = temp.join("local");
    repo(&local);
    link(&local, remote.as_str()).unwrap();
    commit_file(&local, "one", "one");
    assert_eq!(fetch(&local).unwrap(), ());
    assert_eq!(commit(&local, REMOTE_HEAD).unwrap(), None);
    assert_eq!(push(&local).unwrap(), PushOutcome::Pushed);
    assert_eq!(
        git(&remote, &["rev-parse", "refs/heads/main"]),
        git(&local, &["rev-parse", "HEAD"])
    );
    assert_eq!(
        commit(&local, REMOTE_HEAD).unwrap(),
        commit(&local, "HEAD").unwrap()
    );
}

#[test]
fn fetch_tracks_the_default_remote_branch_and_pushes_there() {
    let (_guard, temp) = canonical_temp_dir();
    let remote = temp.join("remote.git");
    bare(&remote);
    let seed = temp.join("seed");
    repo(&seed);
    commit_file(&seed, "one", "one");
    git(&seed, &["branch", "trunk"]);
    git(&seed, &["push", remote.as_str(), "HEAD:refs/heads/main"]);
    git(&seed, &["push", remote.as_str(), "HEAD:refs/heads/trunk"]);
    git(&remote, &["symbolic-ref", "HEAD", "refs/heads/trunk"]);
    let local = temp.join("local");
    repo(&local);
    link(&local, remote.as_str()).unwrap();
    git(
        &local,
        &["config", "remote.origin.followRemoteHEAD", "create"],
    );
    commit_file(&local, "local", "local");
    fetch(&local).unwrap();
    assert_eq!(
        commit(&local, REMOTE_HEAD).unwrap().unwrap(),
        git(&remote, &["rev-parse", "trunk"])
    );
    merge(&local, REMOTE_HEAD, "join").unwrap();
    commit_file(&local, "later", "later");
    assert_eq!(push(&local).unwrap(), PushOutcome::Pushed);
    assert_eq!(
        git(&remote, &["rev-parse", "trunk"]),
        git(&local, &["rev-parse", "HEAD"])
    );
}

#[test]
fn histories_that_never_met_are_joined_and_have_met_since() {
    let (_guard, temp) = canonical_temp_dir();
    let remote = temp.join("remote.git");
    bare(&remote);
    let seed = temp.join("seed");
    repo(&seed);
    commit_file(&seed, "skills/remote/README.md", "r");
    git(&seed, &["push", remote.as_str(), "HEAD:refs/heads/main"]);
    let local = temp.join("local");
    repo(&local);
    link(&local, remote.as_str()).unwrap();
    commit_file(&local, "skills/local/README.md", "l");
    fetch(&local).unwrap();
    assert_eq!(common_ancestor(&local, "HEAD", REMOTE_HEAD).unwrap(), None);
    let remote_commit = commit(&local, REMOTE_HEAD).unwrap().unwrap();
    merge(&local, &remote_commit, "join").unwrap();
    assert_eq!(
        common_ancestor(&local, "HEAD", &remote_commit)
            .unwrap()
            .as_deref(),
        Some(remote_commit.as_str())
    );
    assert_eq!(folders(&local, "HEAD", "skills").unwrap().len(), 2);
}

#[test]
fn files_preserve_paths_and_folder_ids_follow_content() {
    let (_guard, temp) = canonical_temp_dir();
    let a = temp.join("a");
    repo(&a);
    fs::ensure_dir(&a.join("skills/notes")).unwrap();
    fs::ensure_dir(&a.join("skills/lint")).unwrap();
    for name in ["SKILL.md", "a b.md", "ação \"x\".md"] {
        fs::write_text(&a.join("skills/notes").join(name), "same").unwrap();
    }
    fs::write_text(&a.join("skills/lint/SKILL.md"), "lint").unwrap();
    fs::write_text(&a.join("skills/notes/other.md"), "first").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("SKILL.md", a.join("skills/link")).unwrap();
    git(&a, &["add", "--all"]);
    git(&a, &["commit", "--quiet", "-m", "files"]);
    let submodule_commit = git(&a, &["rev-parse", "HEAD"]);
    git(
        &a,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{submodule_commit},skills/submodule"),
        ],
    );
    git(&a, &["commit", "--quiet", "-m", "add submodule"]);

    let b = temp.join("b");
    repo(&b);
    fs::ensure_dir(&b.join("skills/notes")).unwrap();
    fs::ensure_dir(&b.join("skills/lint")).unwrap();
    for name in ["SKILL.md", "a b.md", "ação \"x\".md"] {
        fs::write_text(&b.join("skills/notes").join(name), "same").unwrap();
    }
    fs::write_text(&b.join("skills/lint/SKILL.md"), "lint").unwrap();
    fs::write_text(&b.join("skills/notes/other.md"), "second").unwrap();
    git(&b, &["add", "--all"]);
    git(&b, &["commit", "--quiet", "-m", "files"]);

    let folders_a = folders(&a, "HEAD", "skills").unwrap();
    let folders_b = folders(&b, "HEAD", "skills").unwrap();
    assert_eq!(folders_a.get("lint"), folders_b.get("lint"));
    assert_ne!(folders_a.get("notes"), folders_b.get("notes"));
    let listed = files(&a, "HEAD").unwrap();
    assert_eq!(listed.len(), 7);
    assert!(listed.contains(&camino::Utf8PathBuf::from("skills/notes/a b.md")));
    assert!(listed.contains(&camino::Utf8PathBuf::from("skills/notes/ação \"x\".md")));
    assert!(listed.contains(&camino::Utf8PathBuf::from("skills/link")));
    assert!(listed.contains(&camino::Utf8PathBuf::from("skills/submodule")));
}

#[test]
fn fetch_leaves_worktree_and_index_untouched_and_empty_remote_clears_head() {
    let (_guard, temp) = canonical_temp_dir();
    let remote = temp.join("remote.git");
    bare(&remote);
    let seed = temp.join("seed");
    repo(&seed);
    commit_file(&seed, "tracked", "old");
    git(&seed, &["push", remote.as_str(), "HEAD:refs/heads/main"]);
    let local = temp.join("local");
    repo(&local);
    link(&local, remote.as_str()).unwrap();
    commit_file(&local, "tracked", "local");
    fetch(&local).unwrap();
    fs::write_text(&local.join("tracked"), "edited").unwrap();
    fs::write_text(&local.join("staged"), "staged").unwrap();
    git(&local, &["add", "staged"]);
    fs::write_text(&local.join("new"), "new").unwrap();
    let head = git(&local, &["rev-parse", "HEAD"]);
    let status = git(&local, &["status", "--porcelain"]);
    commit_file(&seed, "next", "next");
    git(&seed, &["push", remote.as_str(), "HEAD:refs/heads/main"]);
    fetch(&local).unwrap();
    assert_eq!(git(&local, &["rev-parse", "HEAD"]), head);
    assert_eq!(git(&local, &["status", "--porcelain"]), status);
    assert_eq!(
        commit(&local, REMOTE_HEAD).unwrap(),
        Some(git(&seed, &["rev-parse", "HEAD"]))
    );
    let empty = temp.join("empty.git");
    bare(&empty);
    git(&local, &["remote", "set-url", "origin", empty.as_str()]);
    fetch(&local).unwrap();
    assert_eq!(commit(&local, REMOTE_HEAD).unwrap(), None);
}

#[test]
fn a_missing_remote_default_falls_back_to_the_only_branch_then_main() {
    let (_guard, temp) = canonical_temp_dir();
    let remote = temp.join("remote.git");
    bare(&remote);
    let seed = temp.join("seed");
    repo(&seed);
    commit_file(&seed, "one", "one");
    git(&seed, &["push", remote.as_str(), "HEAD:refs/heads/dev"]);
    git(&remote, &["symbolic-ref", "HEAD", "refs/heads/gone"]);
    let local = temp.join("local");
    repo(&local);
    link(&local, remote.as_str()).unwrap();
    git(
        &local,
        &["config", "remote.origin.followRemoteHEAD", "never"],
    );
    fetch(&local).unwrap();
    assert_eq!(
        commit(&local, REMOTE_HEAD).unwrap().unwrap(),
        git(&seed, &["rev-parse", "HEAD"])
    );
    let main_remote = temp.join("main.git");
    bare(&main_remote);
    git(
        &seed,
        &["push", main_remote.as_str(), "HEAD:refs/heads/dev"],
    );
    git(
        &seed,
        &["push", main_remote.as_str(), "HEAD:refs/heads/main"],
    );
    git(&main_remote, &["symbolic-ref", "HEAD", "refs/heads/gone"]);
    let main_local = temp.join("main-local");
    repo(&main_local);
    link(&main_local, main_remote.as_str()).unwrap();
    git(
        &main_local,
        &["config", "remote.origin.followRemoteHEAD", "never"],
    );
    fetch(&main_local).unwrap();
    assert_eq!(
        commit(&main_local, REMOTE_HEAD).unwrap().unwrap(),
        git(&seed, &["rev-parse", "HEAD"])
    );
    git(&seed, &["push", remote.as_str(), "HEAD:refs/heads/main"]);
    git(&seed, &["push", remote.as_str(), "HEAD:refs/heads/next"]);
    let crowded = temp.join("crowded.git");
    bare(&crowded);
    git(&seed, &["push", crowded.as_str(), "HEAD:refs/heads/dev"]);
    git(&seed, &["push", crowded.as_str(), "HEAD:refs/heads/next"]);
    git(&crowded, &["symbolic-ref", "HEAD", "refs/heads/gone"]);
    let second = temp.join("second");
    repo(&second);
    link(&second, crowded.as_str()).unwrap();
    let error = fetch(&second).unwrap_err().to_string();
    assert!(error.contains("dev, next"));
}

#[test]
fn a_remote_that_is_ahead_is_never_written_over() {
    let (_guard, temp) = canonical_temp_dir();
    let remote = temp.join("remote.git");
    bare(&remote);
    let local = temp.join("local");
    repo(&local);
    link(&local, remote.as_str()).unwrap();
    commit_file(&local, "base", "base");
    push(&local).unwrap();
    let other = temp.join("other");
    repo(&other);
    git(&other, &["fetch", remote.as_str(), "main"]);
    git(&other, &["checkout", "-b", "main", "FETCH_HEAD"]);
    commit_file(&other, "remote", "remote");
    git(&other, &["push", remote.as_str(), "HEAD:refs/heads/main"]);
    commit_file(&local, "local", "local");
    let remote_tip = git(&remote, &["rev-parse", "refs/heads/main"]);
    assert!(matches!(
        push(&local).unwrap(),
        PushOutcome::NonFastForward(_)
    ));
    assert_eq!(git(&remote, &["rev-parse", "refs/heads/main"]), remote_tip);
}

#[test]
fn a_deleted_followed_branch_is_selected_again() {
    let (_guard, temp) = canonical_temp_dir();
    let remote = temp.join("remote.git");
    bare(&remote);
    let seed = temp.join("seed");
    repo(&seed);
    commit_file(&seed, "base", "base");
    git(&seed, &["push", remote.as_str(), "HEAD:refs/heads/main"]);
    let local = temp.join("local");
    repo(&local);
    link(&local, remote.as_str()).unwrap();
    fetch(&local).unwrap();
    git(&seed, &["push", remote.as_str(), "HEAD:refs/heads/trunk"]);
    git(&remote, &["symbolic-ref", "HEAD", "refs/heads/trunk"]);
    git(&remote, &["update-ref", "-d", "refs/heads/main"]);
    fetch(&local).unwrap();
    assert_eq!(
        commit(&local, REMOTE_HEAD).unwrap().unwrap(),
        git(&seed, &["rev-parse", "HEAD"])
    );
}

#[test]
fn merge_conflicts_leave_the_worktree_for_inspection() {
    let (_guard, temp) = canonical_temp_dir();
    let local = temp.join("local");
    repo(&local);
    commit_file(&local, "lint/SKILL.md", "local");
    let other = temp.join("other");
    repo(&other);
    commit_file(&other, "lint/SKILL.md", "remote");
    let remote_commit = git(&other, &["rev-parse", "HEAD"]);
    git(&local, &["fetch", other.as_str(), "HEAD"]);
    let error = merge(&local, &remote_commit, "join")
        .unwrap_err()
        .to_string();
    assert!(error.contains("conflict"), "{error}");
    assert_eq!(git(&local, &["rev-parse", "MERGE_HEAD"]), remote_commit);
    assert!(git(&local, &["status", "--porcelain"]).contains("lint/SKILL.md"));
}

#[test]
fn a_rename_does_not_pass_changes_to_a_similar_file() {
    let (_guard, temp) = canonical_temp_dir();
    let local = temp.join("local");
    repo(&local);
    commit_file(
        &local,
        "lint/SKILL.md",
        "same pointer\nsource: lint\nsha: old\n",
    );
    let other = temp.join("other");
    git(&temp, &["clone", "--quiet", local.as_str(), other.as_str()]);
    git(&other, &["config", "user.name", "Test"]);
    git(&other, &["config", "user.email", "test@example.invalid"]);
    git(&other, &["config", "commit.gpgsign", "false"]);
    fs::ensure_dir(&other.join("fmt")).unwrap();
    git(&other, &["mv", "lint/SKILL.md", "fmt/SKILL.md"]);
    fs::write_text(
        &other.join("fmt/SKILL.md"),
        "same pointer\nsource: fmt\nsha: remote\n",
    )
    .unwrap();
    git(&other, &["add", "--all"]);
    git(&other, &["commit", "--quiet", "-m", "rename pointer"]);
    let remote_commit = git(&other, &["rev-parse", "HEAD"]);
    fs::write_text(
        &local.join("lint/SKILL.md"),
        "same pointer\nsource: lint\nsha: local\n",
    )
    .unwrap();
    git(&local, &["add", "--all"]);
    git(&local, &["commit", "--quiet", "-m", "change lint"]);
    git(&local, &["fetch", other.as_str(), "HEAD"]);
    assert!(merge(&local, &remote_commit, "join").is_err());
    assert_eq!(
        fs::read_text(&local.join("fmt/SKILL.md"))
            .unwrap()
            .as_deref(),
        Some("same pointer\nsource: fmt\nsha: remote\n")
    );
    assert_eq!(
        fs::read_text(&local.join("lint/SKILL.md"))
            .unwrap()
            .as_deref(),
        Some("same pointer\nsource: lint\nsha: local\n")
    );
}

#[test]
fn a_path_git_had_is_found_after_it_is_gone() {
    let (_guard, repo) = canonical_temp_dir();
    let commit = |message: &str| {
        git(&repo, &["add", "--all"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "commit",
                "--quiet",
                "--allow-empty",
                "-m",
                message,
            ],
        );
    };
    git(&repo, &["init", "--quiet", "--initial-branch=main"]);
    commit("start");
    git(&repo, &["branch", "side"]);
    fs::ensure_dir(&repo.join("skills/old")).unwrap();
    fs::write_text(&repo.join("skills/old/SKILL.md"), "x").unwrap();
    commit("add");
    fs::remove_path(&repo.join("skills/old")).unwrap();
    commit("remove");

    let had = |path: &str| ever_tracked(&repo, "HEAD", path).unwrap();
    assert!(had("skills/old"));
    assert!(!had("skills/never"));
    assert!(!had("skills/o*"));

    // The same after a merge that takes nothing from the side that had it.
    git(&repo, &["checkout", "--quiet", "side"]);
    commit("other");
    git(
        &repo,
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "merge",
            "--quiet",
            "--no-ff",
            "-m",
            "merge",
            "main",
        ],
    );
    assert!(had("skills/old"));
    assert!(ever_tracked(&repo, "missing", "skills/old").is_err());
}

/// `ls` stands for a verifier: it refuses the options of one, and git puts what
/// it says about that in the log.
#[cfg(unix)]
#[test]
fn a_reflog_read_takes_nothing_a_signature_verifier_says() {
    let (_guard, dir) = canonical_temp_dir();
    repo(&dir);
    commit_file(&dir, "a", "a");
    let plain = git(&dir, &["cat-file", "commit", "HEAD"]);
    let (headers, message) = plain.split_once("\n\n").unwrap();
    let signed = dir.join(".git/signed");
    fs::write_text(
        &signed,
        &format!(
            "{headers}\ngpgsig -----BEGIN PGP SIGNATURE-----\n \n x\n \
             -----END PGP SIGNATURE-----\n\n{message}\n"
        ),
    )
    .unwrap();
    let id = git(
        &dir,
        &["hash-object", "-t", "commit", "-w", signed.as_str()],
    )
    .trim()
    .to_owned();
    git(&dir, &["config", "gpg.program", "ls"]);
    git(&dir, &["config", "log.showSignature", "true"]);
    keep_unsent(&dir, &id).unwrap();
    move_head(&dir, Some(&id), commit(&dir, "HEAD").unwrap().as_deref()).unwrap();

    assert_eq!(unsent(&dir).unwrap(), std::slice::from_ref(&id));
    assert_eq!(head_moves(&dir).unwrap().first(), Some(&(id, true)));
}
