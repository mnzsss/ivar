use std::collections::BTreeMap;

use super::*;
use crate::domain::mcp::{McpAuth, McpOauth};

/// One server of each kind: proxied, a `url` server marked `auth: "oauth"`
/// with no client, a `url` server with no login, and a stdio server.
fn one_of_each() -> Vec<McpServerDef> {
    vec![
        McpServerDef::new("linear", "http")
            .url("https://mcp.linear.app/mcp")
            .auth(McpAuth::Oauth)
            .oauth(
                McpOauth::new("client-1", "IVAR_MCP_ACME_LINEAR_SECRET")
                    .token_url("https://mcp.linear.app/token")
                    .resource("https://mcp.linear.app/mcp"),
            ),
        McpServerDef::new("sentry", "http")
            .url("https://mcp.sentry.dev/mcp")
            .auth(McpAuth::Oauth),
        McpServerDef::new("open", "http").url("https://mcp.example.com/mcp"),
        McpServerDef::new("files", "local")
            .command("npx")
            .args(vec!["@mcp/fs".to_owned()])
            .env(BTreeMap::from([(
                "TOKEN".to_owned(),
                "{env:TOKEN}".to_owned(),
            )])),
    ]
}

fn materialised(provider: Provider, servers: &[McpServerDef]) -> String {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(provider.mcp_config_path());
    materialise_mcp(&path, provider, servers, &hall()).unwrap();
    fs::read_text(&path).unwrap().unwrap()
}

fn json_doc(provider: Provider, servers: &[McpServerDef]) -> serde_json::Value {
    serde_json::from_str(&materialised(provider, servers)).unwrap()
}

fn strings(item: &toml_edit::Item) -> Vec<&str> {
    item.as_array()
        .unwrap()
        .iter()
        .filter_map(|value| value.as_str())
        .collect()
}

fn keys(item: &toml_edit::Item) -> Vec<&str> {
    let mut keys: Vec<&str> = item
        .as_table()
        .unwrap()
        .iter()
        .map(|(key, _)| key)
        .collect();
    keys.sort_unstable();
    keys
}

#[test]
fn claude_code_and_t3_run_every_server_through_the_proxy() {
    let proxy = |name: &str| serde_json::json!({ "type": "stdio", "command": "ivar", "args": ["mcp", "proxy", name] });
    for provider in [Provider::ClaudeCode, Provider::T3] {
        assert_eq!(
            json_doc(provider, &one_of_each())["mcpServers"],
            serde_json::json!({
                "acme-linear": proxy("linear"),
                "acme-sentry": proxy("sentry"),
                "acme-open": proxy("open"),
                "acme-files": proxy("files"),
            }),
            "{provider}"
        );
    }
}

#[test]
fn opencode_runs_every_server_through_the_proxy() {
    let proxy = |name: &str| serde_json::json!({ "type": "local", "command": ["ivar", "mcp", "proxy", name] });
    assert_eq!(
        json_doc(Provider::OpenCode, &one_of_each())["mcp"],
        serde_json::json!({
            "acme-linear": proxy("linear"),
            "acme-sentry": proxy("sentry"),
            "acme-open": proxy("open"),
            "acme-files": proxy("files"),
        })
    );
}

#[test]
fn omp_runs_every_server_through_the_proxy() {
    let proxy = |name: &str| serde_json::json!({ "type": "stdio", "command": "ivar", "args": ["mcp", "proxy", name] });
    assert_eq!(
        json_doc(Provider::Omp, &one_of_each())["mcpServers"],
        serde_json::json!({
            "acme-linear": proxy("linear"),
            "acme-sentry": proxy("sentry"),
            "acme-open": proxy("open"),
            "acme-files": proxy("files"),
        })
    );
}

#[test]
fn codex_runs_every_server_through_the_proxy() {
    let doc: toml_edit::DocumentMut = materialised(Provider::Codex, &one_of_each())
        .parse()
        .unwrap();
    let servers = &doc["mcp_servers"];

    for name in ["linear", "sentry", "open", "files"] {
        let entry = &servers[format!("acme-{name}").as_str()];
        assert_eq!(keys(entry), ["args", "command"], "{name}");
        assert_eq!(entry["command"].as_str(), Some("ivar"), "{name}");
        assert_eq!(strings(&entry["args"]), ["mcp", "proxy", name], "{name}");
    }
}

#[test]
fn a_proxied_servers_name_is_one_untouched_argument() {
    let name = "team docs/v2;$x";
    let key = format!("acme-{name}");
    let servers = [McpServerDef::new(name, "http")
        .url("https://mcp.example.com/mcp")
        .oauth(McpOauth::public("cid"))];

    assert_eq!(
        json_doc(Provider::ClaudeCode, &servers)["mcpServers"][key.as_str()]["args"],
        serde_json::json!(["mcp", "proxy", name])
    );
    let codex: toml_edit::DocumentMut = materialised(Provider::Codex, &servers).parse().unwrap();
    assert_eq!(
        strings(&codex["mcp_servers"][key.as_str()]["args"]),
        ["mcp", "proxy", name]
    );
}
