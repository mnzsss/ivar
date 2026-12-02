use crate::domain::mcp::CredentialState;
use crate::providers::codex::live::parse_mcp_list;

/// Shape of `codex mcp list --json`, measured against codex-cli 0.172.0.
const REAL_CODEX_OUTPUT: &str = r#"[
  {"name": "acme-ivar", "enabled": true, "transport": {"type": "stdio", "command": "ivar"}, "auth_status": "unsupported"},
  {"name": "acme-figma", "enabled": true, "transport": {"type": "streamable_http", "url": "https://mcp.figma.com/mcp"}, "auth_status": "o_auth"},
  {"name": "acme-docs", "enabled": true, "transport": {"type": "streamable_http", "url": "https://d.example/mcp"}, "auth_status": "not_logged_in"},
  {"name": "acme-bearer", "enabled": true, "transport": {"type": "streamable_http", "url": "https://b.example/mcp"}, "auth_status": "bearer_token"},
  {"name": "acme-new", "enabled": true, "transport": {"type": "streamable_http", "url": "https://n.example/mcp"}, "auth_status": "unknown"}
]"#;

#[test]
fn parses_real_codex_mcp_list_json() {
    let states = parse_mcp_list(REAL_CODEX_OUTPUT);
    assert_eq!(states.get("acme-ivar"), Some(&CredentialState::NotRequired));
    assert_eq!(
        states.get("acme-figma"),
        Some(&CredentialState::Authenticated)
    );
    assert_eq!(states.get("acme-docs"), Some(&CredentialState::Missing));
    assert_eq!(
        states.get("acme-bearer"),
        Some(&CredentialState::Authenticated)
    );
    assert_eq!(states.get("acme-new"), Some(&CredentialState::Unknown));
}

#[test]
fn an_unrecognised_status_fails_closed_to_unknown() {
    let states =
        parse_mcp_list(r#"[{"name": "x", "auth_status": "from_the_future"}, {"name": "y"}]"#);
    assert_eq!(states.get("x"), Some(&CredentialState::Unknown));
    assert_eq!(states.get("y"), Some(&CredentialState::Unknown));
}

#[test]
fn output_that_is_not_the_json_list_yields_no_states() {
    assert!(parse_mcp_list("No MCP servers configured yet.").is_empty());
    assert!(parse_mcp_list("").is_empty());
    assert!(parse_mcp_list(r#"{"name": "x"}"#).is_empty());
}
