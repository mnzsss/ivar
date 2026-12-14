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
fn claude_code_and_t3_run_only_the_proxied_server_through_the_proxy() {
    for provider in [Provider::ClaudeCode, Provider::T3] {
        assert_eq!(
            json_doc(provider, &one_of_each())["mcpServers"],
            serde_json::json!({
                "acme-linear": {
                    "type": "stdio",
                    "command": "ivar",
                    "args": ["mcp", "proxy", "linear"],
                },
                "acme-sentry": { "type": "http", "url": "https://mcp.sentry.dev/mcp" },
                "acme-open": { "type": "http", "url": "https://mcp.example.com/mcp" },
                "acme-files": {
                    "type": "stdio",
                    "command": "npx",
                    "args": ["@mcp/fs"],
                    "env": { "TOKEN": "{env:TOKEN}" },
                },
            }),
            "{provider}"
        );
    }
}

#[test]
fn opencode_runs_only_the_proxied_server_through_the_proxy() {
    assert_eq!(
        json_doc(Provider::OpenCode, &one_of_each())["mcp"],
        serde_json::json!({
            "acme-linear": { "type": "local", "command": ["ivar", "mcp", "proxy", "linear"] },
            "acme-sentry": { "type": "remote", "url": "https://mcp.sentry.dev/mcp" },
            "acme-open": { "type": "remote", "url": "https://mcp.example.com/mcp" },
            "acme-files": {
                "type": "local",
                "command": ["npx", "@mcp/fs"],
                "environment": { "TOKEN": "{env:TOKEN}" },
            },
        })
    );
}

#[test]
fn omp_gives_the_proxied_server_no_auth_block() {
    assert_eq!(
        json_doc(Provider::Omp, &one_of_each())["mcpServers"],
        serde_json::json!({
            "acme-linear": {
                "type": "stdio",
                "command": "ivar",
                "args": ["mcp", "proxy", "linear"],
            },
            "acme-sentry": {
                "type": "http",
                "url": "https://mcp.sentry.dev/mcp",
                "auth": { "type": "oauth", "credentialId": "mcp_oauth_ivar:acme-sentry" },
            },
            "acme-open": {
                "type": "http",
                "url": "https://mcp.example.com/mcp",
                "auth": { "type": "oauth", "credentialId": "mcp_oauth_ivar:acme-open" },
            },
            "acme-files": {
                "type": "stdio",
                "command": "npx",
                "args": ["@mcp/fs"],
                "env": { "TOKEN": "{env:TOKEN}" },
            },
        })
    );
}

#[test]
fn codex_runs_only_the_proxied_server_through_the_proxy() {
    let doc: toml_edit::DocumentMut = materialised(Provider::Codex, &one_of_each())
        .parse()
        .unwrap();
    let servers = &doc["mcp_servers"];

    let linear = &servers["acme-linear"];
    assert_eq!(keys(linear), ["args", "command"]);
    assert_eq!(linear["command"].as_str(), Some("ivar"));
    assert_eq!(strings(&linear["args"]), ["mcp", "proxy", "linear"]);

    for (name, url) in [
        ("acme-sentry", "https://mcp.sentry.dev/mcp"),
        ("acme-open", "https://mcp.example.com/mcp"),
    ] {
        assert_eq!(keys(&servers[name]), ["url"], "{name}");
        assert_eq!(servers[name]["url"].as_str(), Some(url), "{name}");
    }

    let files = &servers["acme-files"];
    assert_eq!(keys(files), ["args", "command", "env"]);
    assert_eq!(files["command"].as_str(), Some("npx"));
    assert_eq!(strings(&files["args"]), ["@mcp/fs"]);
    assert_eq!(files["env"]["TOKEN"].as_str(), Some("{env:TOKEN}"));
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
