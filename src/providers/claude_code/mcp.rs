use crate::domain::mcp::McpServerDef;

pub(crate) const ROOT_KEY: &str = "mcpServers";

/// Claude Code's spelling of the stdio entry every server gets (the
/// `ivar mcp proxy` one): `type: stdio`, `command` and `args`.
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
