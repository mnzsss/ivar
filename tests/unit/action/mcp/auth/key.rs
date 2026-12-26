#![allow(clippy::unwrap_used, clippy::panic, clippy::indexing_slicing)]

use super::super::support::declare_server;
use super::*;
use crate::domain::mcp::{CredentialState, McpServerDef};
use crate::error::WriteHuman as _;
use crate::store::layout::Layout;
use crate::test_support::{seeded_hall, store_mcp_token};

const KEY: &str = "sk-fixed-key";
const URL: &str = "https://keyed.example/mcp";

fn hall() -> (tempfile::TempDir, camino::Utf8PathBuf) {
    let (guard, root) = seeded_hall();
    declare_server(&root, McpServerDef::new("keyed", "http").url(URL));
    (guard, root)
}

fn input() -> AuthInput {
    AuthInput {
        server: "keyed".to_owned(),
        provider: None,
        all_providers: false,
        force: false,
        account_label: None,
        token_stdin: true,
    }
}

fn store(
    root: &camino::Utf8Path,
    input: &AuthInput,
    stdin: &str,
    answer: KeyCheck,
) -> Outcome<AuthOutcome> {
    store_key(
        &Ctx::new(root.to_path_buf()),
        input,
        || Ok(stdin.to_owned()),
        |url, key| {
            assert_eq!((url, key), (URL, KEY));
            answer
        },
    )
}

fn stored(root: &camino::Utf8Path) -> Option<McpToken> {
    mcp_tokens::read(&Layout::at(root.to_path_buf()), "keyed").unwrap()
}

/// Every surface a report reaches.
fn everything(report: &Report<AuthOutcome>) -> String {
    let mut human = Vec::new();
    report.value.write_human(&mut human).unwrap();
    format!(
        "{}{}{report:?}",
        String::from_utf8(human).unwrap(),
        serde_json::to_string(report).unwrap()
    )
}

#[test]
fn an_accepted_key_is_stored_as_the_token_and_ivar_json_is_untouched() {
    let (_guard, root) = hall();
    let layout = Layout::at(root.clone());
    let manifest = crate::infra::fs::read_text(&layout.manifest()).unwrap();

    let report = store(&root, &input(), &format!("{KEY}\n"), KeyCheck::Accepted).unwrap();

    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(report.value.runs[0].auth_method, AuthMethod::StaticKey);
    assert!(!everything(&report).contains(KEY));
    let token = stored(&root).unwrap();
    assert_eq!(token.access_token, KEY);
    assert_eq!(token.server_url, URL);
    assert_eq!(token.auth_mode, AuthMode::None);
    assert!(token.token_endpoint.is_empty() && token.client_id.is_empty());
    assert!(token.refresh_token.is_none() && token.expires_at.is_none());
    assert!(token.resource.is_none() && token.client_secret.is_none());
    assert_eq!(
        mcp_tokens::state(Some(&token), URL, 1.0),
        CredentialState::Authenticated
    );
    assert_eq!(
        crate::infra::fs::read_text(&layout.manifest()).unwrap(),
        manifest
    );
}

#[test]
fn a_stored_key_writes_the_proxy_entry_of_every_listed_provider() {
    let (_guard, root) = hall();
    let layout = Layout::at(root.clone());

    let report = store(&root, &input(), KEY, KeyCheck::Accepted).unwrap();

    assert!(!report.value.runs.is_empty());
    for run in &report.value.runs {
        let config = crate::infra::fs::read_text(&layout.mcp_config(&run.provider))
            .unwrap()
            .unwrap();
        assert!(config.contains("proxy"), "{config}");
        assert!(config.contains("keyed"), "{config}");
        assert!(!config.contains(KEY));
    }
}

#[test]
fn a_key_replaces_a_login_without_force_and_takes_a_label() {
    let (_guard, root) = hall();
    store_mcp_token(&root, "keyed", Some("refresh"), None);
    let labelled = AuthInput {
        account_label: Some("work".to_owned()),
        ..input()
    };

    store(&root, &labelled, KEY, KeyCheck::Accepted).unwrap();

    let token = stored(&root).unwrap();
    assert_eq!(token.access_token, KEY);
    assert_eq!(token.account_label.as_deref(), Some("work"));
    assert!(token.refresh_token.is_none());
}

#[test]
fn a_refused_key_stores_and_replaces_nothing() {
    let (_guard, root) = hall();
    store_mcp_token(&root, "keyed", Some("refresh"), None);
    let before = stored(&root);

    let failure = store(&root, &input(), KEY, KeyCheck::Refused(403)).unwrap_err();

    assert_eq!(failure.code, "mcp.key_refused");
    assert!(!format!("{failure:?}").contains(KEY));
    assert_eq!(stored(&root), before);
}

#[test]
fn an_unchecked_key_is_stored_with_a_warning() {
    let (_guard, root) = hall();

    let answer = KeyCheck::Unchecked("no answer within 30s".to_owned());
    let report = store(&root, &input(), KEY, answer).unwrap();

    assert!(!report.is_clean());
    let codes: Vec<&str> = report.warnings.iter().map(|w| w.code).collect();
    assert_eq!(codes, ["mcp.key_unchecked"]);
    assert!(!everything(&report).contains(KEY));
    assert_eq!(stored(&root).unwrap().access_token, KEY);
}

#[rstest::rstest]
#[case::empty("")]
#[case::only_a_line_break("\n")]
#[case::a_space("two words")]
#[case::a_leading_space(" key")]
#[case::a_tab("a\tb")]
#[case::two_lines("one\ntwo\n")]
#[case::a_blank_second_line("one\n\n")]
#[case::a_control_character("a\u{7}b")]
#[case::not_ascii("chavé")]
fn an_invalid_key_calls_no_server(#[case] stdin: &str) {
    let (_guard, root) = hall();

    let failure = store_key(
        &Ctx::new(root.clone()),
        &input(),
        || Ok(stdin.to_owned()),
        |_, _| panic!("the server must not be called"),
    )
    .unwrap_err();

    assert_eq!(failure.code, "mcp.key_invalid");
    assert_eq!(stored(&root), None);
}

#[test]
fn the_final_line_break_is_taken_off() {
    assert_eq!(valid_key("k\r\n").unwrap(), "k");
    assert_eq!(valid_key("k\n").unwrap(), "k");
}

#[test]
fn a_stdio_server_takes_no_key_and_reads_nothing() {
    let (_guard, root) = seeded_hall();
    declare_server(
        &root,
        McpServerDef::new("keyed", "local").command("keyed-mcp"),
    );

    let failure = store_key(
        &Ctx::new(root.clone()),
        &input(),
        || panic!("stdin must not be read"),
        |_, _| panic!("the server must not be called"),
    )
    .unwrap_err();

    assert_eq!(failure.code, "mcp.key_stdio");
}
