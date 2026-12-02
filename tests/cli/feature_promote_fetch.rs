//! `ivar feature promote` when the fetch that looks for a remote-only
//! feature branch fails: promotion still succeeds off the base, and the
//! verb exits `1` with `feature.remote_fetch_failed` under `--json`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use serde_json::Value;

use crate::common::{declare_repos, git, hall_root, ivar, seeded_repo};

#[test]
fn feature_promote_fetch_failure_warns_and_exits_one() {
    let (_guard, root) = hall_root();
    ivar()
        .current_dir(&root)
        .args(["init", "--name", "acme", "--provider", "claude-code"])
        .assert()
        .code(0);
    let origin = seeded_repo(&root.parent().unwrap().join("origins/api"), "main");
    declare_repos(&root, &[("api", &origin, "main")]);
    ivar().current_dir(&root).arg("sync").assert().code(0);
    ivar()
        .current_dir(&root)
        .args(["feature", "create", "checkout"])
        .assert()
        .code(0);
    let gone = root.parent().unwrap().join("gone.git");
    git(
        &root.join(".ivar/repos/api/.bare"),
        &["remote", "set-url", "origin", gone.as_str()],
    );

    let assert = ivar()
        .current_dir(&root)
        .env_remove("IVAR_SESSION_ID")
        .args(["--json", "feature", "promote", "checkout", "api"])
        .assert()
        .code(1);

    let value: Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(value["warnings"][0]["code"], "feature.remote_fetch_failed");
    assert_eq!(value["warnings"][0]["subject"], "api");
    assert!(root.join(".ivar/repos/api/checkout").is_dir());
}
