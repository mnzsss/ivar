// tests/unit/providers/omp/auth.rs
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::infra::proc::Output;
use crate::providers::omp::auth::{credential_id, verify_result_from_output};

#[test]
fn token_value_in_stdout_does_not_leak_into_verify_failure() {
    let secret_token = "secret_access_token_should_never_leak_99999";
    let binding = "mcp_oauth:profile:default:https://acme.example.com/mcp";

    // When `omp token` exits non-zero, but has written the token to stdout and stderr is empty:
    let output = Output {
        code: Some(1),
        stdout: secret_token.to_owned(),
        stderr: String::new(),
    };

    let err = verify_result_from_output(&output, binding).unwrap_err();
    let rendered_debug = format!("{err:?}");
    let rendered_display = format!("{err}");
    let rendered_what = &err.what;
    let rendered_expected = err.expected.as_deref().unwrap_or_default();
    let rendered_actual = err.actual.as_deref().unwrap_or_default();

    assert!(
        !rendered_debug.contains(secret_token),
        "token leaked into Debug: {rendered_debug}"
    );
    assert!(
        !rendered_display.contains(secret_token),
        "token leaked into Display: {rendered_display}"
    );
    assert!(
        !rendered_what.contains(secret_token),
        "token leaked into what: {rendered_what}"
    );
    assert!(
        !rendered_expected.contains(secret_token),
        "token leaked into expected: {rendered_expected}"
    );
    assert!(
        !rendered_actual.contains(secret_token),
        "token leaked into actual: {rendered_actual}"
    );
}

#[test]
fn credential_id_is_per_hall_and_outside_the_reserved_profile_prefix() {
    let id = credential_id("acme-linear");
    assert_eq!(id, "mcp_oauth_ivar:acme-linear");
    assert!(id.starts_with("mcp_oauth_"));
    assert!(!id.starts_with("mcp_oauth:profile:"));
}
