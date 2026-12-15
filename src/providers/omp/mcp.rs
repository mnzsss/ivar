use crate::domain::mcp::McpServerDef;

pub(crate) const ROOT_KEY: &str = "mcpServers";

/// The hall-root MCP file omp also reads; sync removes this hall's servers
/// from it. omp lets `opencode.json`'s `mcp` entries win over this file, so a
/// leftover copy of the hall's servers here is dead config.
pub(crate) const LEGACY_ROOT_CONFIG: &str = "mcp.json";

/// OMP's spelling of the stdio entry every server gets (the `ivar mcp proxy`
/// one): `type: stdio`, `command` and `args`.
pub(crate) fn server_doc(server: &McpServerDef) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    object.insert("type".to_owned(), serde_json::json!("stdio"));
    if let Some(command) = &server.command {
        object.insert("command".to_owned(), serde_json::json!(command));
    }
    if let Some(args) = &server.args {
        object.insert("args".to_owned(), serde_json::json!(args));
    }
    serde_json::Value::Object(object)
}
