// tests/unit/providers/mcp.rs
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::domain::mcp::McpServerDef;
use crate::domain::provider::Provider;
use crate::providers::{mcp_root_key, mcp_server_doc};

/// The entry every provider gets for a server: `ivar mcp proxy <server>`.
fn proxy() -> McpServerDef {
    McpServerDef::new("figma", "http")
        .url("https://mcp.figma.com/mcp")
        .proxy_entry()
}

#[test]
fn claude_code_renders_the_proxy_as_a_stdio_server() {
    assert_eq!(
        mcp_server_doc(Provider::ClaudeCode, &proxy()),
        serde_json::json!({
            "type": "stdio",
            "command": "ivar",
            "args": ["mcp", "proxy", "figma"]
        })
    );
    assert_eq!(mcp_root_key(Provider::ClaudeCode), "mcpServers");
}

#[test]
fn opencode_renders_the_proxy_as_one_command_array() {
    assert_eq!(
        mcp_server_doc(Provider::OpenCode, &proxy()),
        serde_json::json!({
            "type": "local",
            "command": ["ivar", "mcp", "proxy", "figma"]
        })
    );
    assert_eq!(mcp_root_key(Provider::OpenCode), "mcp");
}

#[test]
fn omp_renders_the_proxy_as_a_stdio_server_with_no_auth() {
    assert_eq!(
        mcp_server_doc(Provider::Omp, &proxy()),
        serde_json::json!({
            "type": "stdio",
            "command": "ivar",
            "args": ["mcp", "proxy", "figma"]
        })
    );
    assert_eq!(mcp_root_key(Provider::Omp), "mcpServers");
}

#[test]
fn codex_renders_the_proxy_with_no_type_key() {
    assert_eq!(
        mcp_server_doc(Provider::Codex, &proxy()),
        serde_json::json!({
            "command": "ivar",
            "args": ["mcp", "proxy", "figma"]
        })
    );
}
