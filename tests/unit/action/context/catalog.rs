#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::action::Ctx;
use crate::action::context::inspect::{InspectInput, inspect_with};
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

fn fake_tool() -> serde_json::Value {
    serde_json::json!({
        "name": "lookup",
        "description": "plain",
        "inputSchema": { "type": "object" }
    })
}

fn bearer_catalog(
    _: &Layout,
    server: &crate::domain::mcp::McpServerDef,
    _: &[(String, String)],
    bearer: Option<&str>,
    _: std::time::Duration,
) -> Result<Vec<serde_json::Value>, crate::infra::mcp_catalog::Error> {
    assert_ne!(
        server.name, "unauthed",
        "a proxied server with no hall token was contacted"
    );
    if bearer == Some("t0k") {
        Ok(vec![fake_tool()])
    } else {
        Err(crate::infra::mcp_catalog::Error::Failed)
    }
}

#[test]
fn a_proxied_server_is_measured_with_the_hall_token_and_skipped_without_one() {
    use crate::domain::mcp::{McpOauth, McpServerDef};
    use crate::infra::oauth::AuthMode;
    use crate::store::manifest::Manifest;
    use crate::store::mcp_tokens::{self, McpToken};

    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let url = "https://authed.invalid/mcp";
    let manifest = Manifest::read(&layout)
        .unwrap()
        .unwrap()
        .with_mcp_servers(vec![
            McpServerDef::new("authed", "http")
                .url(url)
                .oauth(McpOauth::public("cid")),
            McpServerDef::new("unauthed", "http")
                .url("https://unauthed.invalid/mcp")
                .oauth(McpOauth::public("cid")),
        ])
        .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    mcp_tokens::write(
        &layout,
        "authed",
        &McpToken {
            server_url: url.to_owned(),
            token_endpoint: "https://authed.invalid/token".to_owned(),
            resource: None,
            client_id: "cid".to_owned(),
            client_secret: None,
            auth_mode: AuthMode::None,
            access_token: "t0k".to_owned(),
            refresh_token: None,
            expires_at: None,
            account_label: None,
            login_id: None,
        },
    )
    .unwrap();
    let input = InspectInput {
        class: Some("tool_schema".to_owned()),
        hall_only: true,
        live_mcp: true,
        ..InspectInput::default()
    };

    let live = inspect_with(&Ctx::new(root), &input, bearer_catalog)
        .unwrap()
        .value;

    let source = |name: &str| live.sources.iter().find(|s| s.origin == name).unwrap();
    assert_eq!(
        source("authed").bytes,
        Some(fake_tool().to_string().len() as u64)
    );
    assert!(source("unauthed").bytes.is_none());
    assert!(live.findings.iter().any(|f| {
        f.subject == source("unauthed").id
            && f.code == "context.measurement_gap"
            && f.message.contains("run `ivar mcp auth unauthed`")
    }));
    assert!(!serde_json::to_string(&live).unwrap().contains("t0k"));
}
