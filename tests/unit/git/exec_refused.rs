#![allow(clippy::expect_used)]

use std::time::Duration;

use super::*;

#[test]
fn a_refusal_never_repeats_the_credential_of_an_address() {
    let command = proc::Command::new("sh")
        .arg("-c")
        .arg("echo fatal: https://me:s3cr3t@example.invalid/a.git >&2; exit 3");

    let error = run_with_deadline(&command, Duration::from_secs(10)).expect_err("exit 3");

    let said = error.to_string();
    assert!(said.contains("https://***@example.invalid"), "{said}");
    assert!(!said.contains("s3cr3t"), "{said}");
}
