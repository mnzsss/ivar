//! End-to-end tests for `ivar sync`, driving the compiled binary.
//!
//! The behaviour — idempotence, the receipt, the managed block, per-repo
//! failures becoming warnings — is unit-tested in `src/action/sync/mod.rs` against
//! real git repositories in temp directories. These tests exist for the two
//! things only the real process can prove:
//!
//! - **the exit code contract**: `0` clean, `1` when a `Warning` came back, `2`
//!   for a `Failure`. That mapping lives in `bin/ivar.rs` and nothing below it
//!   can check it.
//! - **`--json` and the human surface reporting the same facts**, because they
//!   are meant to be one value rendered twice.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::common::{declare_repos, hall_root, ivar, seeded_repo};
use predicates::prelude::*;

#[test]
fn a_clean_sync_exits_zero_and_materialises_the_hall() {
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    let origin = seeded_repo(&root.parent().unwrap().join("origins/api"), "main");
    declare_repos(&root, &[("api", &origin, "main")]);

    ivar()
        .current_dir(&root)
        .arg("sync")
        .assert()
        .success()
        .code(0);

    assert!(root.join(".ivar/repos/api/.bare/HEAD").is_file());
    assert!(root.join(".ivar/repos/api/main/README.md").is_file());
    assert!(root.join("CLAUDE.md").is_file());
}

/// The warning channel's whole point, at the process boundary: the run went
/// through, something needs attention, and the exit code says so without
/// claiming the command failed.
#[test]
fn a_repo_that_cannot_be_cloned_exits_one_not_two() {
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    declare_repos(&root, &[("ghost", &root.join("no-such-origin"), "main")]);

    ivar()
        .current_dir(&root)
        .arg("sync")
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("repo ghost"));
}

/// The manifest declaring a branch the remote does not have is a common
/// first-run mistake (`main` versus `master`). git's own refusal names neither
/// the manifest nor the branch that does exist.
#[test]
fn a_branch_the_repo_does_not_have_names_the_one_it_does() {
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    let origin = seeded_repo(&root.parent().unwrap().join("origins/api"), "master");
    declare_repos(&root, &[("api", &origin, "main")]);

    ivar()
        .current_dir(&root)
        .arg("sync")
        .assert()
        .failure()
        .code(1)
        .stderr(predicate::str::contains("master"));
}

#[test]
fn syncing_outside_a_hall_exits_two_and_points_at_init() {
    let (_guard, root) = hall_root();

    ivar()
        .current_dir(&root)
        .arg("sync")
        .assert()
        .failure()
        .code(2)
        .stderr(predicate::str::contains("ivar init"));
}

#[test]
fn json_and_human_surfaces_carry_the_same_facts() {
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    let origin = seeded_repo(&root.parent().unwrap().join("origins/api"), "main");
    declare_repos(&root, &[("api", &origin, "main")]);

    let json_output = ivar()
        .current_dir(&root)
        .args(["sync", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&json_output).expect("valid json");
    assert_eq!(value["root"], root.as_str());
    let entries = value["entries"].as_array().expect("entries is an array");
    assert!(
        entries
            .iter()
            .any(|e| e["surface"] == "repo api" && e["label"] == "bare clone"),
        "expected a bare-clone entry in {entries:?}"
    );

    // A second sync, on a hall that is now current, renders the same facts for
    // a human: the root, and every surface the JSON listed.
    let human = String::from_utf8(
        ivar()
            .current_dir(&root)
            .arg("sync")
            .assert()
            .success()
            .get_output()
            .stdout
            .clone(),
    )
    .expect("utf8 output");
    assert!(human.contains(root.as_str()));
    assert!(human.contains("repo api"));
    assert!(human.contains("claude-code"));
}

/// `git pull && ivar sync` is the daily command. If the second run rewrote
/// anything, every run would leave a spurious modification behind.
#[test]
fn a_second_sync_leaves_every_managed_file_byte_identical() {
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    let origin = seeded_repo(&root.parent().unwrap().join("origins/api"), "main");
    declare_repos(&root, &[("api", &origin, "main")]);
    ivar().current_dir(&root).arg("sync").assert().success();

    let before = [
        std::fs::read(root.join("CLAUDE.md")).unwrap(),
        std::fs::read(root.join(".gitignore")).unwrap(),
        std::fs::read(root.join("ivar.json")).unwrap(),
    ];

    ivar().current_dir(&root).arg("sync").assert().success();

    let after = [
        std::fs::read(root.join("CLAUDE.md")).unwrap(),
        std::fs::read(root.join(".gitignore")).unwrap(),
        std::fs::read(root.join("ivar.json")).unwrap(),
    ];
    assert_eq!(before, after);
}

#[test]
fn omp_init_and_sync_never_write_the_omp_profile() {
    let (_hall_guard, root) = hall_root();
    let (_home_guard, home) = hall_root();
    let run = |args: &[&str]| {
        ivar()
            .current_dir(&root)
            .env("HOME", &home)
            .env_remove("PI_CONFIG_DIR")
            .env_remove("OMP_PROFILE")
            .env_remove("PI_PROFILE")
            .args(args)
            .assert()
            .success();
    };

    run(&["init", "--name", "acme", "--provider", "omp"]);
    run(&["sync"]);

    assert!(root.join(".omp/commands/ivar-connect.md").is_file());
    assert!(root.join(".omp/extensions/ivar.js").is_file());
    assert!(
        !home.join(".omp/agent/commands").exists(),
        "ivar must not write into the omp profile commands dir"
    );
}

/// A hall skill may be named `ivar-*`: sync links it once, doctor has nothing
/// to say about it, and a second sync leaves it alone.
#[test]
fn a_hall_skill_named_ivar_is_linked_once_and_is_not_obsolete() {
    let (_guard, root) = hall_root();
    ivar()
        .current_dir(&root)
        .args(["init", "--name", "acme", "--provider", "claude-code"])
        .assert()
        .success();
    ivar()
        .current_dir(&root)
        .args(["provider", "add", "codex"])
        .assert()
        .success();
    let manifest = root.join("ivar.json");
    let mut raw: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    raw["skills"] = serde_json::json!({ "expose_at_root": true });
    std::fs::write(&manifest, raw.to_string()).unwrap();
    let skill = root.join(".ivar/skills/ivar-foo");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: ivar-foo\ndescription: d\n---\n\nBody.\n",
    )
    .unwrap();

    ivar().current_dir(&root).arg("sync").assert().success();

    let doctor = ivar()
        .current_dir(&root)
        .args(["doctor", "--json"])
        .output()
        .unwrap();
    let report = String::from_utf8(doctor.stdout).unwrap();
    serde_json::from_str::<serde_json::Value>(&report).expect("valid json");
    assert!(!report.contains("provider.skill_obsolete"), "{report}");
    for dir in [".claude/skills", ".agents/skills"] {
        assert!(root.join(dir).join("ivar-foo/SKILL.md").is_file());
    }

    let state = root.join(".ivar/skills/state.json");
    let before = std::fs::read(&state).unwrap();
    let second = ivar()
        .current_dir(&root)
        .args(["sync", "--json"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&second).expect("valid json");
    let entries = value["entries"].as_array().expect("entries is an array");
    assert!(
        entries
            .iter()
            .any(|e| e["label"] == "hall skills" && e["change"] == "unchanged"),
        "{entries:?}"
    );
    assert!(
        entries.iter().all(|e| e["label"] != "skill ivar-foo"),
        "{entries:?}"
    );
    assert_eq!(std::fs::read(&state).unwrap(), before);
}
