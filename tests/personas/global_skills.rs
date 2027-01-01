//! Global skills survive an interrupted command and a sync between machines.

use std::os::unix::fs::PermissionsExt;

use camino::Utf8Path;
use predicates::prelude::*;

use super::support::{home, isolated_ivar, run_ok};
use crate::common::{git, hall_root, temp_ceilings};

#[test]
fn global_skill_made_again_after_an_interrupted_removal_is_removed() {
    let (_guard, root) = hall_root();
    let home = home(&root);
    std::fs::create_dir_all(&home).unwrap();
    run_ok(
        &root,
        &["skill", "create", "notes", "-g", "--description", "Notes"],
    );
    let global = home.join(".ivar/global");
    // What a removal leaves when it stops before deleting what it moved away.
    let left = global.join("staging/removed-notes");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("SKILL.md"), "old").unwrap();

    run_ok(&root, &["skill", "remove", "notes", "-g"]);

    assert!(!global.join("repo/skills/notes").exists());
    assert!(!left.exists());
}

#[test]
fn an_empty_folder_left_by_a_removed_global_skill_goes_on_the_next_sync() {
    let (_guard, root) = hall_root();
    let home = home(&root);
    std::fs::create_dir_all(&home).unwrap();
    let origin = root.parent().unwrap().join("skills.git");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "--quiet", "--bare"]);
    run_ok(&root, &["init", "-g", "--origin", origin.as_str()]);
    run_ok(
        &root,
        &["skill", "create", "old", "-g", "--description", "Old"],
    );
    run_ok(&root, &["skill", "sync", "-g"]);
    run_ok(&root, &["skill", "remove", "old", "-g"]);
    run_ok(&root, &["skill", "sync", "-g"]);
    // What a removal leaves when the disk refuses to delete the folder.
    let folder = home.join(".ivar/global/repo/skills/old");
    std::fs::create_dir_all(&folder).unwrap();

    run_ok(&root, &["skill", "sync", "-g"]);

    assert!(!folder.exists());
}

#[test]
fn an_unreadable_download_leaves_the_other_skills_and_its_agent_link_alone() {
    let (_guard, root) = hall_root();
    let home = home(&root);
    std::fs::create_dir_all(&home).unwrap();
    run_ok(
        &root,
        &["skill", "create", "notes", "-g", "--description", "Notes"],
    );
    let global = home.join(".ivar/global");
    // A skill from GitHub as a sync leaves it, written by hand: a persona has
    // no network.
    let sha = "1111111111111111111111111111111111111111";
    let pointer = global.join("repo/skills/lint");
    std::fs::create_dir_all(&pointer).unwrap();
    std::fs::write(
        pointer.join("SKILL.md"),
        format!(
            "---\nname: lint\ndescription: Lint\nsource:\n  repo: owner/toolkit\n  \
             path: skills/lint\n  ref: main\n  sha: '{sha}'\n---\n"
        ),
    )
    .unwrap();
    let downloads = global.join("downloads/lint");
    std::fs::create_dir_all(downloads.join(sha)).unwrap();
    std::fs::write(downloads.join(sha).join("SKILL.md"), "content").unwrap();
    run_ok(&root, &["skill", "enable", "lint", "-g"]);
    let link = home.join(".claude/skills/lint");
    let linked = std::fs::read_link(&link).unwrap();

    let chmod = |mode| {
        std::fs::set_permissions(&downloads, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    chmod(0o000);
    // Permissions do not stop root.
    if std::fs::read_dir(&downloads).is_ok() {
        chmod(0o755);
        return;
    }
    let listed = run_ok(&root, &["skill", "list", "-g"]);
    run_ok(&root, &["skill", "disable", "notes", "-g"]);
    run_ok(&root, &["skill", "enable", "notes", "-g"]);
    chmod(0o755);

    assert!(listed.to_string().contains("notes"), "{listed}");
    assert!(
        listed
            .to_string()
            .contains("skill.global.download_unreadable"),
        "{listed}"
    );
    assert!(home.join(".claude/skills/notes/SKILL.md").exists());
    assert_eq!(std::fs::read_link(&link).unwrap(), linked);
}

#[test]
fn an_unchanged_env_follows_the_repository_after_a_conflict() {
    use camino::Utf8Path;

    let (_guard, root) = hall_root();
    let remote = root.join("remote.git");
    std::fs::create_dir_all(&remote).unwrap();
    git(&remote, &["init", "--bare", "-q", "-b", "main"]);
    let (a, b) = (root.join("a"), root.join("b"));
    let ivar = |home: &Utf8Path, args: &[&str]| {
        std::fs::create_dir_all(home).unwrap();
        isolated_ivar(home)
            .current_dir(home)
            .args(args)
            .arg("--json")
            .output()
            .unwrap()
    };
    let ok = |home: &Utf8Path, args: &[&str]| {
        let output = ivar(home, args);
        let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["ok"], true, "{args:?}: {value}");
    };
    let sync = ["skill", "sync", "-g"];
    let skill = |home: &Utf8Path| home.join(".ivar/global/repo/skills/notes");
    let write = |home: &Utf8Path, file: &str, text: &str| {
        std::fs::write(skill(home).join(file), text).unwrap();
    };
    // A `.env` only goes in by hand.
    let commit_env = |text: &str| {
        write(&a, ".env", text);
        let repo = a.join(".ivar/global/repo");
        git(&repo, &["add", "-f", "skills/notes/.env"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=a",
                "-c",
                "user.email=a@ivar.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "by hand",
            ],
        );
    };
    ok(&a, &["init", "-g", "--origin", remote.as_str()]);
    ok(
        &a,
        &["skill", "create", "notes", "-g", "--description", "Notes"],
    );
    commit_env("A=1");
    ok(&a, &sync);
    ok(&b, &["init", "-g", "--origin", remote.as_str()]);
    ok(&b, &sync);
    write(
        &a,
        "SKILL.md",
        "---\nname: notes\ndescription: There\n---\n",
    );
    commit_env("A=2");
    ok(&a, &sync);
    write(&b, "SKILL.md", "---\nname: notes\ndescription: Here\n---\n");
    let refused: serde_json::Value = serde_json::from_slice(&ivar(&b, &sync).stdout).unwrap();
    let command = refused["fix_actions"][0]["command"]
        .as_str()
        .unwrap_or_else(|| panic!("no command: {refused}"));

    let pasted = std::process::Command::new("sh")
        .args(["-c", command])
        .envs(crate::common::temp_ceilings())
        .env("HOME", &b)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(pasted.status.success(), "{pasted:?}");
    ok(&b, &sync);

    assert_eq!(
        std::fs::read_to_string(skill(&b).join(".env")).unwrap(),
        "A=2"
    );
}

#[test]
fn global_sync_does_not_replace_an_ignored_link_with_a_folder_from_another_machine() {
    let (_first_guard, first) = hall_root();
    let (_second_guard, second) = hall_root();
    let origin = first.parent().unwrap().join("skills.git");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "--bare", "--initial-branch=main"]);
    for root in [&first, &second] {
        std::fs::create_dir_all(home(root)).unwrap();
        run_ok(root, &["init", "-g", "--origin", origin.as_str()]);
    }
    run_ok(
        &first,
        &["skill", "create", "notes", "-g", "--description", "Notes"],
    );
    run_ok(&first, &["skill", "sync", "-g"]);
    run_ok(&second, &["skill", "sync", "-g"]);
    // The second machine keeps `data` elsewhere and tells git to ignore it.
    let repo = home(&second).join(".ivar/global/repo");
    let elsewhere = home(&second).join("data");
    std::fs::create_dir_all(&elsewhere).unwrap();
    let link = repo.join("skills/notes/data");
    std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
    std::fs::write(repo.join(".git/info/exclude"), "skills/notes/data\n").unwrap();
    let data = home(&first).join(".ivar/global/repo/skills/notes/data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("x.md"), "theirs").unwrap();
    run_ok(&first, &["skill", "sync", "-g"]);

    let output = isolated_ivar(&home(&second))
        .current_dir(&second)
        .args(["skill", "sync", "-g", "--json"])
        .output()
        .unwrap();

    let said = String::from_utf8_lossy(&output.stdout);
    assert!(!output.status.success(), "{said}");
    assert!(said.contains("skill.global.ignored_file"), "{said}");
    assert_eq!(std::fs::read_link(&link).unwrap(), elsewhere);
    assert!(!elsewhere.join("x.md").exists());
}

#[test]
fn text_taken_out_after_a_refused_global_sync_is_never_sent() {
    let (_guard, root) = hall_root();
    let home = home(&root);
    std::fs::create_dir_all(&home).unwrap();
    let origin = root.parent().unwrap().join("skills.git");
    std::fs::create_dir_all(&origin).unwrap();
    git(
        &origin,
        &["init", "--quiet", "--bare", "--initial-branch=main"],
    );
    run_ok(&root, &["init", "-g", "--origin", origin.as_str()]);
    run_ok(
        &root,
        &["skill", "create", "notes", "-g", "--description", "Notes"],
    );
    run_ok(&root, &["skill", "sync", "-g"]);
    let file = home.join(".ivar/global/repo/skills/notes/token.md");
    std::fs::write(&file, "TOKEN-123\n").unwrap();
    let hook = origin.join("hooks/pre-receive");
    std::fs::create_dir_all(origin.join("hooks")).unwrap();
    std::fs::write(&hook, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();

    let refused = isolated_ivar(&home)
        .current_dir(&root)
        .args(["skill", "sync", "-g", "--json"])
        .output()
        .unwrap();
    std::fs::write(&file, "nothing\n").unwrap();
    std::fs::remove_file(&hook).unwrap();
    run_ok(&root, &["skill", "sync", "-g"]);

    let said = String::from_utf8_lossy(&refused.stdout);
    assert!(said.contains("skill.global.push_refused"), "{said}");
    let sent = git_output(&home, &["-C", origin.as_str(), "log", "-p", "main"]);
    assert!(sent.contains("nothing"), "{sent}");
    assert!(!sent.contains("TOKEN-123"), "{sent}");
}

/// `git <args>` with the config of `home` only, and its output.
fn git_output(home: &Utf8Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .envs(temp_ceilings())
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_file_replaced_by_a_folder_of_an_env_file_is_removed_on_the_other_machine() {
    let ((_one, first), (_two, second)) = (hall_root(), hall_root());
    let remote = first.parent().unwrap().join("remote.git");
    let remote = remote.as_str();
    std::fs::create_dir_all(home(&first)).unwrap();
    std::fs::create_dir_all(home(&second)).unwrap();
    git_output(
        &home(&first),
        &["init", "--quiet", "--bare", "--initial-branch=main", remote],
    );
    for machine in [&first, &second] {
        run_ok(machine, &["init", "-g", "--origin", remote]);
    }
    let data = |machine: &Utf8Path| home(machine).join(".ivar/global/repo/skills/notes/data");
    let sync = |machine: &Utf8Path| run_ok(machine, &["skill", "sync", "-g"]);
    run_ok(
        &first,
        &["skill", "create", "notes", "-g", "--description", "Notes"],
    );
    std::fs::write(data(&first), "data\n").unwrap();
    sync(&first);
    sync(&second);
    assert!(data(&second).is_file());

    std::fs::remove_file(data(&second)).unwrap();
    std::fs::create_dir(data(&second)).unwrap();
    std::fs::write(data(&second).join(".env"), "SECRET=1\n").unwrap();
    sync(&second);
    sync(&first);

    assert!(!data(&first).exists());
    assert!(data(&second).join(".env").is_file());
    let sent = git_output(
        &home(&first),
        &["-C", remote, "ls-tree", "-r", "--name-only", "main"],
    );
    assert!(!sent.contains("skills/notes/data"), "{sent}");
    isolated_ivar(&home(&second))
        .current_dir(&second)
        .args(["skill", "status", "-g"])
        .assert()
        .success()
        .stdout(predicate::str::contains("Not sent yet").not());
}
