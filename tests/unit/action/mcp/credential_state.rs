#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::domain::mcp::McpOauth;
use crate::infra::oauth::AuthMode;
use crate::store::mcp_tokens::McpToken;
use crate::test_support::utf8_temp_dir;

fn linear() -> McpServerDef {
    McpServerDef::new("linear", "http").url("https://mcp.linear.app/mcp")
}

fn proxied() -> McpServerDef {
    linear().oauth(McpOauth::public("client"))
}

fn token(refresh: Option<&str>, expires_at: Option<f64>) -> McpToken {
    McpToken {
        server_url: "https://mcp.linear.app/mcp".to_owned(),
        token_endpoint: "https://mcp.linear.app/token".to_owned(),
        resource: None,
        client_id: "client".to_owned(),
        client_secret: None,
        auth_mode: AuthMode::None,
        access_token: "at".to_owned(),
        refresh_token: refresh.map(str::to_owned),
        expires_at,
    }
}

fn states(layout: &Layout, server: &McpServerDef) -> Vec<CredentialState> {
    Provider::ALL
        .iter()
        .map(|&p| server_credential_state(layout, server, p, "acme-linear"))
        .collect()
}

#[test]
fn a_proxied_server_reads_the_hall_store_the_same_for_every_provider() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    assert_eq!(states(&layout, &proxied()), [CredentialState::Missing; 4]);

    mcp_tokens::write(&layout, "linear", &token(Some("rt"), Some(1.0))).unwrap();
    assert_eq!(
        states(&layout, &proxied()),
        [CredentialState::Authenticated; 4]
    );

    mcp_tokens::write(&layout, "linear", &token(None, Some(1.0))).unwrap();
    assert_eq!(states(&layout, &proxied()), [CredentialState::Expired; 4]);
}

#[test]
fn a_token_stored_for_another_url_is_missing() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    mcp_tokens::write(&layout, "linear", &token(Some("rt"), None)).unwrap();
    let moved = McpServerDef::new("linear", "http")
        .url("https://other.test/mcp")
        .oauth(McpOauth::public("client"));

    assert_eq!(states(&layout, &moved), [CredentialState::Missing; 4]);
}

#[test]
fn an_unreadable_token_file_is_unknown_not_missing() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root.clone());
    crate::infra::fs::write_sensitive_atomic(
        &root.join(".ivar/secrets/mcp-tokens/linear.json"),
        b"{",
    )
    .unwrap();

    assert_eq!(states(&layout, &proxied()), [CredentialState::Unknown; 4]);
}

#[test]
fn a_server_without_an_oauth_block_reads_the_providers_own_store() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    mcp_tokens::write(&layout, "linear", &token(Some("rt"), None)).unwrap();
    let name = "acme-nonexistent-server";

    let state = server_credential_state(&layout, &linear(), Provider::OpenCode, name);

    assert_eq!(
        state,
        providers::credential_state(Provider::OpenCode, name, "https://mcp.linear.app/mcp")
    );
    assert_ne!(state, CredentialState::Authenticated);
}
