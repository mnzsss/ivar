//! Two machines that share their global skills through a repository.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use predicates::prelude::PredicateBooleanExt;

use crate::skill_global::Machine;

#[test]
fn two_machines_share_their_skills_through_a_repository() {
    let (first, second) = (Machine::new(), Machine::new());
    let root = tempfile::tempdir().unwrap();
    let remote = root.path().join("remote.git");
    let remote = remote.to_str().unwrap();
    let status = std::process::Command::new("git")
        .args(["init", "--quiet", "--bare", "--initial-branch=main", remote])
        .status()
        .unwrap();
    assert!(status.success());
    for (machine, id) in [(&first, "notes"), (&second, "audit")] {
        machine
            .ivar(&["init", "-g", "--origin", remote])
            .assert()
            .success();
        machine.create(id).assert().success();
    }
    let agents = "Agents: claude-code. One that is running may need a new conversation to notice.";
    let sync = |machine: &Machine, expected: String| {
        machine
            .ivar(&["skill", "sync", "-g"])
            .assert()
            .success()
            .stdout(expected);
    };

    sync(&first, format!("Sent to {remote}: notes (added)\n"));
    sync(
        &second,
        format!(
            "Received from {remote}: notes (added)\nSent to {remote}: audit (added)\n{agents}\n"
        ),
    );
    let output = first
        .ivar(&["skill", "sync", "-g", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(
        value["root"],
        first.home.join(".ivar/global").to_str().unwrap()
    );
    assert_eq!(value["origin"], remote);
    assert_eq!(value["received"], serde_json::json!({"audit": "added"}));
    assert_eq!(value["sent"], serde_json::json!({}));
    assert_eq!(value["providers"], serde_json::json!(["claude-code"]));
    sync(
        &second,
        format!("The global skills here and in {remote} are the same.\n"),
    );
}

#[cfg(unix)]
/// Two machines with one remote, where the second has yet to receive the
/// skill `big`. The folder holds the remote.
fn skill_to_receive() -> (Machine, Machine, tempfile::TempDir) {
    let (first, second) = (Machine::new(), Machine::new());
    let root = tempfile::tempdir().unwrap();
    let remote = root.path().join("remote.git");
    let remote = remote.to_str().unwrap();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .status()
            .unwrap()
            .success()
    };
    assert!(git(&[
        "init",
        "--quiet",
        "--bare",
        "--initial-branch=main",
        remote
    ]));
    for machine in [&first, &second] {
        machine
            .ivar(&["init", "-g", "--origin", remote])
            .assert()
            .success();
    }
    first.create("big").assert().success();
    let skill = |machine: &Machine| machine.home.join(".ivar/global/repo/skills/big");
    for file in ["a.md", "b.md", "c.md", "d.md"] {
        std::fs::write(skill(&first).join(file), file).unwrap();
    }
    first.ivar(&["skill", "sync", "-g"]).assert().success();
    (first, second, root)
}

/// Git in `second` runs `smudge` on each file it writes there, only where
/// `.git` is a folder: the sync first puts the change together in a copy where
/// it is a file.
fn filter_where_files_move(second: &Machine, smudge: &str) {
    let repo = second.home.join(".ivar/global/repo");
    let smudge = format!("if [ -d .git ]; then {smudge}; fi; cat");
    let set = std::process::Command::new("git")
        .args(["config", "filter.test.smudge", &smudge])
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(set.success());
    std::fs::write(repo.join(".git/info/attributes"), "*.md filter=test\n").unwrap();
}

#[test]
fn a_sync_that_is_interrupted_leaves_no_half_of_a_skill() {
    use std::os::unix::process::CommandExt;
    use std::time::{Duration, Instant};

    let (_first, second, _root) = skill_to_receive();
    let skill = |machine: &Machine| machine.home.join(".ivar/global/repo/skills/big");
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .status()
            .unwrap()
            .success()
    };
    let repo = second.home.join(".ivar/global/repo");
    let repo = repo.to_str().unwrap();
    // A filter that takes its time on each file.
    let started = second.home.join("started");
    filter_where_files_move(&second, &format!(": > '{}'; sleep 0.4", started.display()));

    let mut running = std::process::Command::new(env!("CARGO_BIN_EXE_ivar"))
        .args(["skill", "sync", "-g"])
        .env("IVAR_NO_UPDATE_CHECK", "1")
        .env("HOME", &second.home)
        .env_remove("XDG_CONFIG_HOME")
        .current_dir(&second.home)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .unwrap();
    let wait_for = |what: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !what() {
            assert!(Instant::now() < deadline, "waited too long");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    wait_for(&|| started.exists());
    // What Ctrl-C does: the whole group gets the signal.
    let group = running.id().to_string();
    let killed = std::process::Command::new("sh")
        .args(["-c", "kill -s TERM -- -\"$1\"", "sh", &group])
        .status()
        .unwrap();
    assert!(killed.success());
    assert!(!running.wait().unwrap().success());

    wait_for(&|| git(&["-C", repo, "rev-parse", "--verify", "--quiet", "HEAD"]));
    for file in ["SKILL.md", "a.md", "b.md", "c.md", "d.md"] {
        let text = std::fs::read_to_string(skill(&second).join(file)).unwrap();
        assert!(!text.is_empty(), "{file}");
    }
    second.ivar(&["skill", "sync", "-g"]).assert().success();
}

#[test]
fn a_filter_that_asks_on_the_terminal_does_not_stop_the_sync() {
    use std::time::{Duration, Instant};

    let (_first, second, _root) = skill_to_receive();
    let asked = second.home.join("asked");
    filter_where_files_move(
        &second,
        &format!(
            ": > '{}'; read -r answer 2>/dev/null </dev/tty",
            asked.display()
        ),
    );

    // On a terminal of its own, where nobody types.
    let terminal = portable_pty::native_pty_system()
        .openpty(portable_pty::PtySize::default())
        .unwrap();
    let mut command = portable_pty::CommandBuilder::new(env!("CARGO_BIN_EXE_ivar"));
    command.args(["skill", "sync", "-g"]);
    command.env("IVAR_NO_UPDATE_CHECK", "1");
    command.env("HOME", &second.home);
    command.env_remove("XDG_CONFIG_HOME");
    command.cwd(&second.home);
    let mut running = terminal.slave.spawn_command(command).unwrap();
    drop(terminal.slave);
    let mut output = terminal.master.try_clone_reader().unwrap();
    std::thread::spawn(move || std::io::copy(&mut output, &mut std::io::sink()));

    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = running.try_wait().unwrap() {
            break status;
        }
        if Instant::now() >= deadline {
            running.kill().unwrap();
            panic!("the sync stopped at the question");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success());
    assert!(asked.exists());
}

#[test]
fn a_file_replaced_by_a_folder_of_an_env_file_is_removed_on_the_other_machine() {
    let (first, second) = (Machine::new(), Machine::new());
    let root = tempfile::tempdir().unwrap();
    let remote = root.path().join("remote.git");
    let remote = remote.to_str().unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success());
        String::from_utf8(output.stdout).unwrap()
    };
    git(&["init", "--quiet", "--bare", "--initial-branch=main", remote]);
    for machine in [&first, &second] {
        machine
            .ivar(&["init", "-g", "--origin", remote])
            .assert()
            .success();
    }
    let data = |machine: &Machine| machine.home.join(".ivar/global/repo/skills/notes/data");
    let sync = |machine: &Machine| {
        machine.ivar(&["skill", "sync", "-g"]).assert().success();
    };
    first.create("notes").assert().success();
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
    let sent = git(&["-C", remote, "ls-tree", "-r", "--name-only", "main"]);
    assert!(!sent.contains("skills/notes/data"), "{sent}");
    second
        .ivar(&["skill", "status", "-g"])
        .assert()
        .success()
        .stdout(predicates::str::contains("Not sent yet").not());
}
