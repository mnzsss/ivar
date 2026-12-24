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
