#![allow(clippy::expect_used)]

use std::time::Duration;

use rstest::rstest;

use super::*;

#[rstest]
#[case::a_push(run_with_deadline)]
#[case::a_repo_fetch(run_with_deadline_group)]
fn a_refusal_never_repeats_the_credential_of_an_address(
    #[case] runner: fn(&proc::Command, Duration) -> Result<String, Error>,
) {
    let command = proc::Command::new("sh")
        .arg("-c")
        .arg("echo fatal: https://me:s3cr3t@example.invalid/a.git >&2; exit 3");

    let error = runner(&command, Duration::from_secs(10)).expect_err("exit 3");

    let said = error.to_string();
    assert!(said.contains("https://***@example.invalid"), "{said}");
    assert!(!said.contains("s3cr3t"), "{said}");
}
