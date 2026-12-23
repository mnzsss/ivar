#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::domain::observation::{Importance, Observation};
use camino::Utf8PathBuf;

fn observation(body: &str) -> Observation {
    Observation {
        event_id: "e1".to_owned(),
        source_event: "session.tool".to_owned(),
        occurred_at: "2026-11-04T10:00:00.000000000Z".to_owned(),
        session_id: String::new(),
        native_session_id: "native-1".to_owned(),
        provider: "claude-code".to_owned(),
        ivar_version: "0.19.0".to_owned(),
        feature: String::new(),
        parent_feature: String::new(),
        repo: String::new(),
        origin: String::new(),
        importance: Importance::session_ended(),
        attempt_id: String::new(),
        body: body.to_owned(),
    }
}

fn ctx() -> SanitizeContext {
    SanitizeContext::new(
        Utf8PathBuf::from("/hall"),
        vec!["s3cr3t-env-value".to_owned()],
    )
}

const KNOWN_SECRETS: [&str; 6] = [
    "ghp_0123456789abcdefghijklmnopqrstuvwxyzAB",
    "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789",
    "AKIAIOSFODNN7EXAMPLE",
    "Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload.signature",
    "x-api-key: 0123456789abcdef0123456789abcdef",
    "s3cr3t-env-value",
];

#[test]
fn no_known_secret_survives_sanitization() {
    for secret in KNOWN_SECRETS {
        let clean =
            Sanitized::sanitize(observation(&format!("run with {secret} now")), &ctx()).unwrap();
        let body = &clean.as_observation().body;
        assert!(!body.contains(secret), "{secret} leaked into {body}");
        assert!(body.contains("[REDACTED"), "{body}");
    }
}

#[test]
fn paths_outside_the_hall_are_replaced_and_hall_paths_are_kept() {
    let clean = Sanitized::sanitize(
        observation("cat /home/other/.ssh/config and /hall/ivar/src/lib.rs"),
        &ctx(),
    )
    .unwrap();
    let body = &clean.as_observation().body;
    assert!(!body.contains("/home/other"), "{body}");
    assert!(body.contains("/hall/ivar/src/lib.rs"), "{body}");
}

#[test]
fn a_body_over_the_limit_is_truncated_on_a_char_boundary() {
    let mut context = ctx();
    context.body_limit = 8;

    let clean = Sanitized::sanitize(observation("ééééééééééé"), &context).unwrap();

    assert!(clean.as_observation().body.len() <= 8 + "…".len());
}

#[test]
fn sanitizing_twice_changes_nothing() {
    let once = Sanitized::sanitize(
        observation("token ghp_0123456789abcdefghijklmnopqrstuvwxyzAB"),
        &ctx(),
    )
    .unwrap();
    let twice = Sanitized::sanitize(once.as_observation().clone(), &ctx()).unwrap();
    assert_eq!(once.as_observation(), twice.as_observation());
}

#[test]
fn a_redactor_that_leaves_a_secret_behind_fails_closed() {
    let result = sanitize_with(
        observation("ghp_0123456789abcdefghijklmnopqrstuvwxyzAB"),
        &ctx(),
        |text| text.to_owned(),
    );
    assert_eq!(result.unwrap_err(), SanitizeError::ResidualSecret);
}

#[test]
fn debug_of_the_context_never_prints_env_values() {
    let printed = format!("{:?}", ctx());

    assert!(!printed.contains("s3cr3t-env-value"), "{printed}");
    assert!(printed.contains("1 redacted"), "{printed}");
}

#[test]
fn a_huge_body_is_cut_before_redaction_and_still_never_leaks_a_secret() {
    let secret = "ghp_0123456789abcdefghijklmnopqrstuvwxyzAB";
    let filler = "a ".repeat(10 * 1024 * 1024);
    let body = format!("{filler}{secret}");
    let context = ctx();
    let redactor_input_len = std::cell::Cell::new(0);

    let clean = sanitize_with(observation(&body), &context, |text| {
        redactor_input_len.set(text.len());
        patterns::redact_secrets(text)
    })
    .unwrap();

    assert!(redactor_input_len.get() <= context.body_limit * PRE_REDACTION_FACTOR);
    assert!(clean.as_observation().body.len() <= SanitizeContext::DEFAULT_BODY_LIMIT + 3);
    assert!(!clean.as_observation().body.contains("ghp_"));
}

#[test]
fn a_secret_split_by_the_pre_cut_does_not_survive_when_redaction_shrinks_the_text() {
    let mut context = ctx();
    context.body_limit = 64;
    let pem = format!(
        "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----",
        "A".repeat(449)
    );
    assert_eq!(pem.len(), context.body_limit * PRE_REDACTION_FACTOR - 9);
    let body = format!("{pem} s3cr3t-env-value");

    let clean = Sanitized::sanitize(observation(&body), &context).unwrap();

    assert!(
        !clean.as_observation().body.contains("s3cr3t"),
        "{}",
        clean.as_observation().body
    );
}

#[test]
fn a_body_shortened_by_the_pre_cut_is_marked_even_when_redaction_shrinks_it_under_the_limit() {
    let mut context = ctx();
    context.body_limit = 64;
    let body = format!("sk-{} {}", "a".repeat(400), "z".repeat(400));

    let clean = Sanitized::sanitize(observation(&body), &context).unwrap();

    let stored = &clean.as_observation().body;
    assert!(stored.len() <= context.body_limit, "{stored}");
    assert!(stored.ends_with('…'), "{stored}");
}

#[test]
fn a_body_that_fits_untouched_is_not_marked() {
    let clean = Sanitized::sanitize(observation("short body"), &ctx()).unwrap();

    assert_eq!(clean.as_observation().body, "short body");
}

#[test]
fn redact_text_redacts_like_an_observation_body_under_its_own_limit() {
    let context = ctx();
    let body = "token ghp_0123456789abcdefghijklmnopqrstuvwxyzAB and more";

    let text = redact_text(body, &context, 16 * 1024).unwrap();
    let observed = Sanitized::sanitize(observation(body), &context).unwrap();

    assert_eq!(text, observed.as_observation().body);
    assert!(!text.contains("ghp_0123"));
    assert!(redact_text(&"é".repeat(20), &context, 8).unwrap().len() < "é".repeat(20).len());
}

#[test]
fn find_secrets_names_the_line_and_pattern_and_never_the_secret() {
    let text = "echo start\nexport TOKEN=ghp_0123456789abcdefghijklmnopqrstuvwxyzAB\necho end\n";

    let found = find_secrets(text);

    assert_eq!(
        found,
        vec![SecretFinding {
            line: 2,
            pattern: "github_token"
        }]
    );
    assert!(!format!("{found:?}").contains("ghp_0123"));
}

#[test]
fn find_secrets_reports_the_first_line_of_a_multi_line_private_key_once() {
    let text =
        "a\nb\n-----BEGIN RSA PRIVATE KEY-----\nMIIEowIBAAKCAQEA\n-----END RSA PRIVATE KEY-----\n";

    let found = find_secrets(text);

    assert_eq!(
        found,
        vec![SecretFinding {
            line: 3,
            pattern: "private_key"
        }]
    );
}

#[test]
fn find_secrets_is_empty_for_clean_text_and_unbounded_for_long_text() {
    assert!(find_secrets("echo hello\nls -la\n").is_empty());
    let long = format!("{}\nkey sk-{}\n", "x\n".repeat(50_000), "a".repeat(30));

    let found = find_secrets(&long);

    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found.first().unwrap().line, 50_002);
}

fn json_body(sanitized: &Sanitized<Observation>) -> serde_json::Value {
    serde_json::from_str(&sanitized.as_observation().body).unwrap()
}

#[test]
fn a_json_body_over_the_limit_stays_a_json_object_with_a_truncated_marker() {
    let body = serde_json::json!({
        "tool": "Bash",
        "input": {"command": "x ".repeat(6000)},
        "result": "é".repeat(3000),
    })
    .to_string();

    let clean = Sanitized::sanitize(observation(&body), &ctx()).unwrap();

    let value = json_body(&clean);
    assert!(clean.as_observation().body.len() <= SanitizeContext::DEFAULT_BODY_LIMIT);
    assert_eq!(value["tool"], "Bash");
    assert_eq!(value["truncated"], true);
    assert!(value["result"].as_str().unwrap().ends_with('…'));
}

#[test]
fn redaction_at_the_end_of_a_json_string_does_not_break_the_json() {
    let body = serde_json::json!({
        "tool": "Bash",
        "input": {"command": "export GITHUB_TOKEN=ghp_0123456789abcdefghijklmnopqrstuvwxyzAB"},
        "result": "see https://user:hunter2pass@example.com/x",
    })
    .to_string();

    let clean = Sanitized::sanitize(observation(&body), &ctx()).unwrap();

    let text = &clean.as_observation().body;
    assert!(
        !text.contains("ghp_") && !text.contains("hunter2"),
        "{text}"
    );
    assert_eq!(json_body(&clean)["tool"], "Bash");
}

#[test]
fn sanitizing_a_truncated_json_body_twice_changes_nothing() {
    let body = serde_json::json!({"tool": "Read", "result": "line\n".repeat(5000)}).to_string();

    let once = Sanitized::sanitize(observation(&body), &ctx()).unwrap();
    let twice = Sanitized::sanitize(once.as_observation().clone(), &ctx()).unwrap();

    assert_eq!(once.as_observation(), twice.as_observation());
}

#[test]
fn free_text_that_is_not_a_json_object_keeps_the_text_path() {
    let clean = Sanitized::sanitize(observation("[1, 2] and /home/other/x"), &ctx()).unwrap();

    assert_eq!(clean.as_observation().body, "[1, 2] and <outside-hall>");
}

#[test]
fn a_token_alone_in_an_address_is_a_secret_and_a_user_name_is_not() {
    let token = "https://glpat-0123456789abcdefghij@git.example.com/acme/skills.git";
    let name = "https://deploy@git.example.com/acme/skills.git";

    let clean = redact_text(&format!("clone {token} and {name}"), &ctx(), 4096).unwrap();

    assert_eq!(
        clean,
        format!("clone [REDACTED:url_credentials] and {name}")
    );
    assert_eq!(find_secrets(token).len(), 1);
    assert!(find_secrets(name).is_empty());
}
