use crate::domain::mcp::CredentialState;
use std::collections::BTreeMap;

/// Parses `codex mcp list --json` (a JSON array of servers, each with `name`
/// and `auth_status`; measured against codex-cli 0.172.0) into a map of
/// materialised server name to credential state.
///
/// `auth_status` is `o_auth` or `bearer_token` (a credential exists),
/// `not_logged_in` (needs login), `unsupported` (a stdio server, no login) or
/// `unknown` (Codex could not tell). Output that is not that JSON yields an
/// empty map: the probe has nothing to say, and the caller treats a missing
/// name as unknown.
pub(crate) fn parse_mcp_list(stdout: &str) -> BTreeMap<String, CredentialState> {
    let mut map = BTreeMap::new();
    let Ok(serde_json::Value::Array(servers)) = serde_json::from_str(stdout.trim()) else {
        return map;
    };
    for server in servers {
        let Some(name) = server.get("name").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let state = match server
            .get("auth_status")
            .and_then(serde_json::Value::as_str)
        {
            Some("o_auth" | "bearer_token") => CredentialState::Authenticated,
            Some("not_logged_in") => CredentialState::Missing,
            Some("unsupported") => CredentialState::NotRequired,
            _ => CredentialState::Unknown,
        };
        map.insert(name.to_owned(), state);
    }
    map
}

#[cfg(test)]
#[path = "../../../tests/unit/providers/codex/live.rs"]
mod tests;
