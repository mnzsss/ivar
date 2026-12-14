#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::infra::oauth::AuthMode;
use crate::test_support::seeded_hall;

const URL: &str = "https://mcp.linear.invalid/mcp";

#[test]
fn a_token_with_no_expiry_serves_until_the_server_rejects_it() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let token = McpToken {
        server_url: URL.to_owned(),
        token_endpoint: "https://auth.linear.invalid/token".to_owned(),
        resource: None,
        client_id: "cid".to_owned(),
        client_secret: None,
        auth_mode: AuthMode::None,
        access_token: "at-1".to_owned(),
        refresh_token: None,
        expires_at: None,
    };
    mcp_tokens::write(&layout, "linear", &token).unwrap();
    let source = HallTokens {
        layout: &layout,
        server: "linear",
        url: URL,
    };

    assert_eq!(source.token(None).unwrap().as_deref(), Some("at-1"));

    // Before the rejection: after it, the token is withheld from any URL.
    let moved = HallTokens {
        url: "https://mcp.elsewhere.invalid/mcp",
        ..source
    };
    assert_eq!(moved.token(None).unwrap(), None);

    assert_eq!(source.token(Some("at-1")).unwrap(), None);
    // The rejection is stored, so the next request does not send it again.
    assert_eq!(source.token(None).unwrap(), None);
}

#[test]
fn a_hall_with_no_login_has_no_token() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let source = HallTokens {
        layout: &layout,
        server: "linear",
        url: URL,
    };

    assert_eq!(source.token(None).unwrap(), None);
}
