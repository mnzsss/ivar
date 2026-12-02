use crate::domain::mcp::{McpServerDef, McpTransport};

/// The table the servers hang off in `.codex/config.toml` (measured against
/// codex-cli 0.172.0: `[mcp_servers.<name>]`).
pub(crate) const ROOT_KEY: &str = "mcp_servers";

/// Codex's spelling, as JSON that `harness::config` writes out as TOML.
///
/// A streamable-HTTP server is `url` alone; Codex infers the transport from
/// it (`codex mcp get` reports `transport: streamable_http`). A stdio server
/// is `command`, `args` and an `env` table. There is no `type` key.
pub(crate) fn server_doc(
    _name: &str,
    server: &McpServerDef,
    transport: McpTransport,
) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    match transport {
        McpTransport::Http => {
            if let Some(url) = &server.url {
                object.insert("url".to_owned(), serde_json::json!(url));
            }
        }
        McpTransport::Local => {
            if let Some(command) = &server.command {
                object.insert("command".to_owned(), serde_json::json!(command));
            }
            if let Some(args) = &server.args {
                object.insert("args".to_owned(), serde_json::json!(args));
            }
            if let Some(env) = &server.env {
                object.insert("env".to_owned(), serde_json::json!(env));
            }
        }
    }
    serde_json::Value::Object(object)
}
