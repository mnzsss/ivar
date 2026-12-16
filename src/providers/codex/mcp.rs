use crate::domain::mcp::McpServerDef;

/// The table the servers hang off in `.codex/config.toml` (measured against
/// codex-cli 0.172.0: `[mcp_servers.<name>]`).
pub(crate) const ROOT_KEY: &str = "mcp_servers";

/// Codex's spelling of the stdio entry every server gets (the
/// `ivar mcp proxy` one), as JSON that `harness::config` writes out as TOML:
/// `command` and `args`, with no `type` key.
pub(crate) fn server_doc(server: &McpServerDef) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    if let Some(command) = &server.command {
        object.insert("command".to_owned(), serde_json::json!(command));
    }
    if let Some(args) = &server.args {
        object.insert("args".to_owned(), serde_json::json!(args));
    }
    serde_json::Value::Object(object)
}
