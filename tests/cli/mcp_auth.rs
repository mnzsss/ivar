//! `ivar mcp auth --account-label` refusals, driving the compiled binary.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::common::{hall_root, ivar};

fn hall_with(add: &[&str]) -> (impl Sized, camino::Utf8PathBuf) {
    let (guard, root) = hall_root();
    ivar()
        .current_dir(&root)
        .args(["init", "--provider", "opencode"])
        .assert()
        .success();
    let mut args = vec!["mcp", "add"];
    args.extend_from_slice(add);
    ivar().current_dir(&root).args(args).assert().success();
    (guard, root)
}

#[test]
fn a_label_without_force_is_a_usage_error() {
    let (_guard, root) = hall_with(&["figma"]);
    ivar()
        .current_dir(&root)
        .args(["mcp", "auth", "figma", "--account-label", "work"])
        .assert()
        .code(2)
        .stderr(predicates::str::contains("--force"));
}

#[test]
fn a_label_on_a_stdio_server_is_a_usage_error() {
    let (_guard, root) = hall_with(&["local", "--command", "true"]);
    ivar()
        .current_dir(&root)
        .args(["mcp", "auth", "local", "--force", "--account-label", "work"])
        .assert()
        .code(2)
        .stderr(predicates::str::contains("stdio"));
}

#[test]
fn a_malformed_label_is_a_usage_error() {
    let (_guard, root) = hall_with(&["figma"]);
    ivar()
        .current_dir(&root)
        .args(["mcp", "auth", "figma", "--force", "--account-label", "a b"])
        .assert()
        .code(2)
        .stderr(predicates::str::contains("account label"));

    // A label for a stdio server is refused for that, before its format.
    let (_guard, root) = hall_with(&["local", "--command", "true"]);
    ivar()
        .current_dir(&root)
        .args(["mcp", "auth", "local", "--force", "--account-label", "a b"])
        .assert()
        .code(2)
        .stderr(predicates::str::contains("stdio"));
}
