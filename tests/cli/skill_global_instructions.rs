//! The global instructions, linked into the file each chosen agent reads.

#![allow(clippy::unwrap_used, clippy::expect_used)]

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
