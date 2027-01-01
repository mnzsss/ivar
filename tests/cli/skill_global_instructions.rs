//! The global instructions, linked into the file each chosen agent reads.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use predicates::prelude::*;

use crate::skill_global::Machine;

pub(crate) fn write_source(machine: &Machine, text: &str) {
    let file = machine
        .home
        .join(".ivar/global/repo/instructions/AGENTS.md");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

#[test]
fn init_and_sync_give_the_instructions_to_the_chosen_agents() {
    let machine = Machine::new();
    write_source(&machine, "rules\n");
    let claude = machine.home.join(".claude/CLAUDE.md");
    let codex = machine.home.join(".codex/AGENTS.md");
    let read = |path: &std::path::Path| std::fs::read_to_string(path).unwrap();

    machine
        .ivar(&[
            "init",
            "-g",
            "--provider",
            "claude-code",
            "--provider",
            "codex",
        ])
        .assert()
        .success();

    assert_eq!(read(&claude), "rules\n");
    assert_eq!(read(&codex), "rules\n");
    for other in [".config/opencode/AGENTS.md", ".omp/agent/AGENTS.md"] {
        assert!(!machine.home.join(other).exists(), "{other}");
    }

    std::fs::remove_file(&claude).unwrap();
    machine.ivar(&["skill", "sync", "-g"]).assert().success();
    assert_eq!(read(&claude), "rules\n");
}

#[test]
fn the_answers_say_when_the_instructions_moved() {
    let (a, b) = (Machine::new(), Machine::new());
    let remote = a.home.join("remote.git");
    let remote = remote.to_str().unwrap();
    assert!(
        std::process::Command::new("git")
            .args(["init", "--quiet", "--bare", "--initial-branch=main", remote])
            .status()
            .unwrap()
            .success()
    );
    for machine in [&a, &b] {
        machine
            .ivar(&["init", "-g", "--origin", remote])
            .assert()
            .success();
    }
    let line = |machine: &Machine, args: &[&str], expected: &str| {
        let output = machine.ivar(args).assert().success();
        let text = String::from_utf8_lossy(&output.get_output().stdout).into_owned();
        assert!(text.lines().any(|line| line == expected), "{text}");
    };
    let json = |machine: &Machine, verb: &str| -> serde_json::Value {
        let output = machine
            .ivar(&["skill", verb, "-g", "--json"])
            .assert()
            .success();
        serde_json::from_slice(&output.get_output().stdout).unwrap()
    };
    let status = &["skill", "status", "-g"];
    let sync = &["skill", "sync", "-g"];
    let agents = "Agents: claude-code. One that is running may need a new conversation to notice.";

    a.create("notes").assert().success();
    write_source(&a, "rules\n");
    line(
        &a,
        status,
        "Not sent yet: notes (added), global instructions (added). `ivar skill sync -g` sends it.",
    );
    line(
        &a,
        sync,
        &format!("Sent to {remote}: notes (added), global instructions (added)"),
    );
    let received = json(&b, "sync");
    assert_eq!(
        received["received"],
        serde_json::json!({"notes": "added"}),
        "{received}"
    );
    assert_eq!(
        received["instructions"],
        serde_json::json!({"received": "added"}),
        "{received}"
    );

    write_source(&a, "new rules\n");
    let waiting = json(&a, "status");
    assert_eq!(waiting["pending"], serde_json::json!({}), "{waiting}");
    assert_eq!(waiting["pending_instructions"], "updated", "{waiting}");
    line(
        &a,
        sync,
        &format!("Sent to {remote}: global instructions (updated)"),
    );
    let output = b.ivar(sync).assert().success();
    let text = String::from_utf8_lossy(&output.get_output().stdout).into_owned();
    assert_eq!(
        text.lines().collect::<Vec<_>>(),
        [
            format!("Received from {remote}: global instructions (updated)").as_str(),
            agents
        ]
    );

    let still = json(&a, "status");
    assert!(still.get("pending_instructions").is_none(), "{still}");
    let still = json(&a, "sync");
    assert!(still.get("instructions").is_none(), "{still}");
}

#[test]
fn a_file_of_the_person_stays_and_the_command_says_how_to_adopt_it() {
    let machine = Machine::new();
    write_source(&machine, "rules\n");
    let claude = machine.home.join(".claude/CLAUDE.md");
    std::fs::create_dir_all(claude.parent().unwrap()).unwrap();
    std::fs::write(&claude, "mine\n").unwrap();

    for args in [&["init", "-g"][..], &["skill", "sync", "-g"]] {
        machine.ivar(args).assert().code(1).stderr(
            predicate::str::contains("is something ivar did not install")
                .and(predicate::str::contains("To adopt it, copy its text into")),
        );
    }

    assert_eq!(std::fs::read_to_string(&claude).unwrap(), "mine\n");
    machine.create("notes").assert().success();
}
