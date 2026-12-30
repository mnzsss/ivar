//! Reading one issue through the Linear MCP server the hall declares.
//!
//! Everything that depends on how Linear names its tools and fields is in this
//! file and in the types of [`crate::domain::linear`].

use std::time::Duration;

use serde_json::{Value, json};

use crate::action::context::hall_bearer;
use crate::action::read_manifest;
use crate::domain::linear::Issue;
use crate::domain::mcp::McpServerDef;
use crate::error::{Failure, FixAction};
use crate::infra::mcp_catalog::{self, Error};
use crate::store::layout::Layout;

const TOOL: &str = "RetrieveEntities";
const HOST: &str = "https://mcp.linear.app/";
const TIMEOUT: Duration = Duration::from_secs(20);

/// Read `id` with its documents and its sub-issues, in one call.
///
/// Every refusal says ivar could not compare; none of them says the text
/// changed.
pub(crate) fn issue(layout: &Layout, id: &str) -> Result<Issue, Failure> {
    let manifest = read_manifest(layout)?;
    let server = server(manifest.mcp_servers())?;
    let bearer = hall_bearer(layout, server).map_err(|missing| {
        if missing.unanswered {
            unreachable("the hall's login expired, and the request to renew it failed")
        } else {
            // Not `missing.reason`: it names a command without `--force`.
            not_signed_in(server, "no token on this machine that still works")
        }
    })?;
    let url = server.url.as_deref().unwrap_or_default();
    let answer = mcp_catalog::call(url, TIMEOUT, bearer.as_deref(), TOOL, &question(id)).map_err(
        |error| match error {
            Error::Unauthorized => not_signed_in(server, "Linear refused the hall's token"),
            // JSON-RPC: the method or the tool is unknown, or its arguments are.
            Error::Rpc(code @ (-32601 | -32602)) => unreadable(&format!("JSON-RPC error {code}")),
            Error::Timeout => unreachable("no answer in 20 seconds"),
            Error::Failed | Error::Rpc(_) => unreachable("the request failed"),
        },
    )?;
    parse(id, answer)
}

/// The server named `linear`; without one, the only server at Linear's address.
fn server(servers: &[McpServerDef]) -> Result<&McpServerDef, Failure> {
    let http = |server: &&McpServerDef| server.url.is_some();
    if let Some(server) = servers.iter().filter(http).find(|s| s.name == "linear") {
        return Ok(server);
    }
    let mut at_linear = servers
        .iter()
        .filter(|s| s.url.as_deref().is_some_and(|url| url.starts_with(HOST)));
    if let (Some(server), None) = (at_linear.next(), at_linear.next()) {
        return Ok(server);
    }
    Err(Failure::blocked(
        "linear.no_server",
        "ivar.json does not say which MCP server is Linear",
    )
    .expected("an HTTP server named `linear`, or a single one at `https://mcp.linear.app/`")
    .fix(
        FixAction::safe(
            "linear.add_server",
            "Declare it with `ivar mcp add linear`, then log in with `ivar mcp auth linear`.",
        )
        .command("ivar mcp add linear"),
    ))
}

fn question(id: &str) -> Value {
    let task = json!({
        "identifier": true, "title": true, "url": true, "description": true,
        "status": true, "statusType": true, "trashed": true, "delegate": true,
        "relations": { "select": {
            "relationType": true,
            "issue": { "select": { "identifier": true, "title": true, "statusType": true } }
        }}
    });
    let mut issue = task.clone();
    if let Some(fields) = issue.as_object_mut() {
        fields.insert(
            "documents".to_owned(),
            json!({ "select": { "id": true, "title": true, "url": true, "body": true, "trashed": true } }),
        );
        fields.insert(
            "subIssues".to_owned(),
            json!({ "limit": 100, "select": task }),
        );
    }
    json!({
        "entities": [{ "type": "Issue", "id": id }],
        "selectByType": { "Issue": issue }
    })
}

fn parse(id: &str, mut answer: Value) -> Result<Issue, Failure> {
    if answer.get("isError").and_then(Value::as_bool) == Some(true) {
        let text = answer
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .unwrap_or("no reason given");
        return Err(unreadable(&text.chars().take(300).collect::<String>()));
    }
    let Some(Value::Array(mut entities)) = answer
        .pointer_mut("/structuredContent/entities")
        .map(Value::take)
    else {
        return Err(unreadable("the answer has no list of issues"));
    };
    let Some(entity) = entities.pop() else {
        return Err(Failure::blocked(
            "linear.issue_not_found",
            format!("Linear has no issue `{id}` that this login can see"),
        )
        .fix(FixAction::safe(
            "linear.check_issue",
            "Check the identifier, and that the login reaches the issue's workspace (`ivar mcp auth linear --force` logs in again).",
        )));
    };
    serde_json::from_value(entity).map_err(|error| unreadable(&error.to_string()))
}

fn not_signed_in(server: &McpServerDef, why: &str) -> Failure {
    // Without `--force` nothing happens while the refused token looks valid.
    let command = format!("ivar mcp auth {} --force", server.name);
    Failure::blocked("linear.not_signed_in", "the hall has no valid Linear login")
        .actual(why)
        .fix(
            FixAction::unsafe_(
                "linear.sign_in",
                format!("Ask the person to run `{command}`: it opens the browser once."),
            )
            .command(command),
        )
}

fn unreachable(why: &str) -> Failure {
    Failure::blocked("linear.unreachable", "Linear did not answer")
        .actual(why)
        .fix(FixAction::safe(
            "linear.retry",
            "Run the same command again.",
        ))
}

fn unreadable(why: &str) -> Failure {
    Failure::blocked(
        "linear.unreadable",
        "Linear answered, but not with an issue this ivar can read",
    )
    .actual(why)
    .fix(
        FixAction::safe(
            "linear.upgrade",
            "Run the same command again. If it fails the same way, Linear changed its tool: update ivar.",
        )
        .command("ivar upgrade"),
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/action/linear/read.rs"]
mod tests;
