use crate::domain::mcp::McpServerDef;

/// The key OpenCode hangs its MCP servers off, inside `opencode.json`.
///
/// Sourced, not guessed: `docs/wayfinder/bifrost-open-source/BACKLOG.md`
/// item B19 surveys `vibe-kanban` (Apache-2.0, nine working harness
/// adapters) and records `mcp` + `$schema` for OpenCode verbatim.
pub(crate) const ROOT_KEY: &str = "mcp";

/// OpenCode's spelling of the stdio entry every server gets (the
/// `ivar mcp proxy` one): `type: local` with `command` as one array.
pub(crate) fn server_doc(server: &McpServerDef) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    object.insert("type".to_owned(), serde_json::json!("local"));
    let mut command: Vec<&str> = Vec::new();
    if let Some(binary) = &server.command {
        command.push(binary);
    }
    if let Some(args) = &server.args {
        command.extend(args.iter().map(String::as_str));
    }
    if !command.is_empty() {
        object.insert("command".to_owned(), serde_json::json!(command));
    }
    serde_json::Value::Object(object)
}
