//! `ivar doctor` exits 1 on an error, 0 on a warning or info, and 1 on a
//! warning too under `--strict`. None of it touches the network.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8PathBuf;

use crate::common::{hall_root, ivar, seeded_repo};

/// A synced hall: nothing for the doctor to report.
fn clean_hall() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    ivar().current_dir(&root).arg("sync").assert().success();
    (guard, root)
}

/// A clean hall plus a legacy `plans/<feature>/` folder, a `warning`.
fn hall_with_a_warning() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = clean_hall();
    std::fs::create_dir_all(root.join("plans/login")).unwrap();
    (guard, root)
}

/// An initialised hall that was never synced: the capture hook is missing, an
/// `error`.
fn hall_with_an_error() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    (guard, root)
}

fn doctor_json(root: &Utf8PathBuf, extra: &[&str], code: i32) -> serde_json::Value {
    let output = ivar()
        .current_dir(root)
        .args(["--json", "doctor"])
        .args(extra)
        .assert()
        .code(code)
        .get_output()
        .stdout
        .clone();
    serde_json::from_slice(&output).expect("valid json")
}

#[test]
fn a_clean_hall_exits_zero_even_with_strict() {
    let (_guard, root) = clean_hall();

    ivar().current_dir(&root).arg("doctor").assert().code(0);
    ivar()
        .current_dir(&root)
        .args(["doctor", "--strict"])
        .assert()
        .code(0);
}

#[test]
fn a_warning_exits_zero_and_is_still_reported() {
    let (_guard, root) = hall_with_a_warning();

    let value = doctor_json(&root, &[], 0);

    assert_eq!(value["schema"], "ivar.doctor/1");
    let capabilities = &value["context_capabilities"][0];
    assert_eq!(capabilities["harness"], "claude-code");
    assert_eq!(
        capabilities["features"]["telemetry_import"]["state"],
        "verified"
    );
    assert_eq!(
        capabilities["features"]["verified_telemetry_version"],
        "2.1.347"
    );
    assert_eq!(value["summary"]["error"], 0);
    assert_eq!(value["summary"]["warning"], 1);
    let finding = &value["findings"][0];
    assert_eq!(finding["code"], "hall.working_docs_legacy_location");
    assert_eq!(finding["severity"], "warning");
    assert_eq!(finding["suppressible"], false);
    assert!(finding["evidence"].is_null());
}

#[test]
fn strict_makes_a_warning_exit_one() {
    let (_guard, root) = hall_with_a_warning();

    let value = doctor_json(&root, &["--strict"], 1);

    // The JSON is the same as without `--strict`: only the exit code moves.
    assert_eq!(value["summary"]["warning"], 1);
}

#[test]
fn an_error_exits_one_with_or_without_strict() {
    let (_guard, root) = hall_with_an_error();

    let value = doctor_json(&root, &[], 1);

    assert_eq!(value["summary"]["error"], 1);
    assert_eq!(
        value["findings"][0]["code"],
        "provider.capture_hook_missing"
    );
    assert_eq!(value["findings"][0]["severity"], "error");
    assert!(value["findings"][0]["fix"]["action"].is_string());
    doctor_json(&root, &["--strict"], 1);
}

#[test]
fn the_human_output_prefixes_each_finding_with_its_severity() {
    let (_guard, root) = hall_with_an_error();

    let output = ivar()
        .current_dir(&root)
        .arg("doctor")
        .assert()
        .code(1)
        .get_output()
        .stdout
        .clone();
    let text = String::from_utf8(output).unwrap();

    assert!(
        text.contains(
            "[error] provider.capture_hook_missing — claude-code has no session capture hook"
        ),
        "{text}"
    );
}

/// A clean hall whose repo `api` ships a `commit` skill that a hall skill of
/// the same name shadows: the repo skill is renamed, an `info`.
fn hall_with_a_prefixed_repo_skill() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    let origin = seeded_repo(&root.parent().unwrap().join("origins").join("api"), "main");
    ivar()
        .current_dir(&root)
        .args(["repo", "add", "api", origin.as_str()])
        .assert()
        .success();
    let repo_skill = root.join(".ivar/repos/api/main/.claude/skills/commit");
    std::fs::create_dir_all(&repo_skill).unwrap();
    std::fs::write(repo_skill.join("SKILL.md"), "---\nname: commit\n---\n").unwrap();
    let hall_skill = root.join(".ivar/skills/commit");
    std::fs::create_dir_all(&hall_skill).unwrap();
    std::fs::write(
        hall_skill.join("SKILL.md"),
        "---\nname: commit\ndescription: commit skill\n---\n\nBody.\n",
    )
    .unwrap();
    ivar().current_dir(&root).arg("sync").assert().success();
    (guard, root)
}

#[test]
fn a_prefixed_repo_skill_is_info_and_exits_zero_even_with_strict() {
    let (_guard, root) = hall_with_a_prefixed_repo_skill();

    let value = doctor_json(&root, &[], 0);

    assert_eq!(value["summary"]["error"], 0, "{value}");
    assert!(value["summary"]["info"].as_u64().unwrap() >= 1, "{value}");
    let finding = value["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "skill.repo_prefixed")
        .expect("skill.repo_prefixed finding");
    assert_eq!(finding["severity"], "info");
    assert!(finding["message"].as_str().unwrap().contains("api--commit"));
    doctor_json(&root, &["--strict"], 0);
}
