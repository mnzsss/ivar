#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use assert_cmd::Command;
use predicates::prelude::*;

struct Machine {
    home: tempfile::TempDir,
}

impl Machine {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        std::fs::write(home.path().join(".gitconfig"), "[user]\n\tname = ivar tests\n\temail = tests@ivar.invalid\n[commit]\n\tgpgsign = false\n").unwrap();
        Self { home }
    }

    fn ivar(&self, args: &[&str]) -> Command {
        let mut command = Command::cargo_bin("ivar").unwrap();
        command
            .env("HOME", self.home.path())
            .current_dir(self.home.path())
            .env("IVAR_NO_UPDATE_CHECK", "1")
            .args(args);
        command
    }
}

#[test]
fn init_sets_the_machine_up_and_never_shows_a_credential() {
    let machine = Machine::new();
    machine
        .ivar(&["init", "-g", "--origin", "backup.git"])
        .assert()
        .success()
        .stdout(predicate::str::contains("ivar skill sync -g"));
    let output = machine
        .ivar(&["init", "-g", "--origin", "https://t0k3n@example.com/x.git"])
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    assert!(!String::from_utf8_lossy(&output).contains("t0k3n"));
}

#[test]
fn a_hall_is_still_created_with_one_provider() {
    let machine = Machine::new();
    let output = machine
        .ivar(&["init", "hall", "--provider", "codex", "--provider", "omp"])
        .assert()
        .code(2)
        .get_output()
        .stderr
        .clone();
    let text = String::from_utf8_lossy(&output);
    assert!(text.contains("ivar provider add"));
    assert!(!machine.home.path().join("hall").exists());
}

#[test]
fn global_json_reports_the_machine_and_its_unlinked_state() {
    let machine = Machine::new();
    let output = machine
        .ivar(&["init", "-g", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(value["ok"], true);
    assert_eq!(
        value["root"],
        machine.home.path().join(".ivar/global").to_str().unwrap()
    );
    assert_eq!(value["providers"], serde_json::json!(["claude-code"]));
    assert_eq!(value["origin"], serde_json::Value::Null);
}

#[test]
fn global_provider_flags_replace_the_machine_list() {
    let machine = Machine::new();
    let output = machine
        .ivar(&[
            "init",
            "-g",
            "--provider",
            "codex",
            "--provider",
            "opencode",
            "--json",
        ])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).unwrap();
    assert_eq!(value["providers"], serde_json::json!(["opencode", "codex"]));
}
