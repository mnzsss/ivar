//! Hall MCP inventory. Only the explicit live inspection invokes the transport.

use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::action::read_manifest;
use crate::domain::context::{
    ContextSource, Delivery, Observability, ObservabilityState, Owner, Scope, SourceClass,
    content_hash,
};
use crate::domain::finding::Finding;
use crate::domain::mcp::{McpServerDef, McpTransport};
use crate::error::Failure;
use crate::infra::{mcp_catalog, tokenize};
use crate::store::layout::Layout;
use crate::store::mcp_secrets::McpSecrets;

const TIMEOUT: Duration = Duration::from_secs(5);
pub(super) type Connect = fn(
    &Layout,
    &McpServerDef,
    &[(String, String)],
    Option<&str>,
    Duration,
) -> Result<Vec<Value>, mcp_catalog::Error>;

#[derive(Debug, Clone, Serialize)]
pub struct ToolSize {
    pub name: String,
    pub schema_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Evidence {
    pub transport: &'static str,
    pub secret_keys: Vec<String>,
    /// Absent when the catalog was unavailable.
    pub tools: Option<Vec<ToolSize>>,
}

#[derive(Debug)]
pub(super) struct Catalog {
    pub source: ContextSource,
    pub evidence: Evidence,
    pub tokens: Option<tokenize::Tokens>,
    pub finding: Option<Finding>,
}

pub(super) fn collect(
    layout: &Layout,
    model: &str,
    live: bool,
    connect: Connect,
) -> Result<Vec<Catalog>, Failure> {
    Ok(read_manifest(layout)?
        .mcp_servers()
        .iter()
        .map(|server| collect_one(layout, model, server, live, connect))
        .collect())
}

fn collect_one(
    layout: &Layout,
    model: &str,
    server: &McpServerDef,
    live: bool,
    connect: Connect,
) -> Catalog {
    let transport = match server.transport() {
        Ok(McpTransport::Local) => "local",
        Ok(McpTransport::Http) => "http",
        Err(_) => "unknown",
    };
    let mut secret_keys: Vec<String> = server
        .env
        .iter()
        .flatten()
        .map(|(key, _)| key.clone())
        .collect();
    secret_keys.extend(
        server
            .oauth
            .iter()
            .filter_map(|oauth| oauth.client_secret_env.clone()),
    );
    secret_keys.sort();
    secret_keys.dedup();

    let mut evidence = Evidence {
        transport,
        secret_keys,
        tools: None,
    };
    let mut source = ContextSource::new(
        SourceClass::ToolSchema,
        &server.name,
        Scope::Hall,
        Owner::Ivar,
        Delivery::Always,
        ObservabilityState::Unknown {
            reason: "static MCP inventory".to_owned(),
        },
        &[],
    );
    if !live {
        return Catalog {
            source,
            evidence,
            tokens: None,
            finding: None,
        };
    }
    let env = local_env(layout, server);
    let bearer = match hall_bearer(layout, server) {
        Ok(bearer) => bearer,
        Err(missing) => return gap(source, evidence, &missing.reason),
    };
    match connect(layout, server, &env, bearer.as_deref(), TIMEOUT)
        .and_then(|tools| summarize(model, &tools, &env))
    {
        Ok((tools, measured, version)) => {
            source.observability = ObservabilityState::Known(Observability::Reported);
            source.version = version;
            evidence.tools = Some(tools);
            Catalog {
                source,
                evidence,
                tokens: Some(measured),
                finding: None,
            }
        }
        Err(error) => {
            let reason = match error {
                mcp_catalog::Error::Timeout => "MCP catalog request timed out",
                _ => "MCP catalog unavailable",
            };
            gap(source, evidence, reason)
        }
    }
}

/// A catalog whose tool schema cost could not be measured, with its finding.
fn gap(mut source: ContextSource, evidence: Evidence, reason: &str) -> Catalog {
    source.observability = ObservabilityState::Unknown {
        reason: reason.to_owned(),
    };
    let finding = Finding::new(
        "context.measurement_gap",
        source.id.to_string(),
        format!("{reason}; tool schema cost is unknown."),
        "",
    );
    Catalog {
        source,
        evidence,
        tokens: None,
        finding: Some(finding),
    }
}

/// Why the hall has no token to send.
pub(crate) struct NoBearer {
    pub(crate) reason: String,
    /// The request to renew the token got no answer, or an error of the token
    /// endpoint: the login may still be good.
    pub(crate) unanswered: bool,
}

/// The hall token of an HTTP server, or `None` for one that declares no login;
/// `Err` carries the reason it is unusable.
pub(crate) fn hall_bearer(
    layout: &Layout,
    server: &McpServerDef,
) -> Result<Option<String>, NoBearer> {
    let Some(url) = server.url.as_deref() else {
        return Ok(None);
    };
    let login = server.declares_login();
    let now_s = crate::infra::clock::now_epoch_secs() as f64;
    let (reason, unanswered) = match crate::store::mcp_tokens::usable_access_token(
        layout,
        &server.name,
        url,
        None,
        now_s,
        &crate::action::mcp::proxy::refresh,
    ) {
        Ok(Some(token)) => return Ok(Some(token)),
        Ok(None) if !login => return Ok(None),
        Ok(None) => (
            format!("no hall token; run `ivar mcp auth {}`", server.name),
            false,
        ),
        Err(failure) if failure.code == "mcp_oauth.endpoint_refused" => (
            format!(
                "hall token unusable; run `ivar mcp auth {} --force`",
                server.name
            ),
            false,
        ),
        Err(failure) => (
            format!(
                "hall token unusable; run `ivar mcp auth {}` if it persists",
                server.name
            ),
            matches!(
                failure.code,
                "oauth.refresh_tokens" | "oauth.refresh_tokens_http"
            ),
        ),
    };
    Err(NoBearer { reason, unanswered })
}

/// Count compact JSON tool definitions, as returned in the catalog. The
/// protocol envelope is excluded. Raw definitions are discarded after counting.
fn summarize(
    model: &str,
    tools: &[Value],
    secrets: &[(String, String)],
) -> Result<(Vec<ToolSize>, tokenize::Tokens, String), mcp_catalog::Error> {
    let plan = tokenize::plan(model);
    let mut total = plan.with_range(0, 0, "");
    let mut evidence = Vec::with_capacity(tools.len());
    let mut hashes = Vec::with_capacity(tools.len());
    for tool in tools {
        let name = tool
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty() && name.len() <= 128)
            .ok_or(mcp_catalog::Error::Failed)?;
        if !tool.get("inputSchema").is_some_and(Value::is_object) {
            return Err(mcp_catalog::Error::Failed);
        }
        let name = if secrets
            .iter()
            .any(|(_, secret)| !secret.is_empty() && name.contains(secret))
        {
            "[redacted]"
        } else {
            name
        };
        let schema = tool.to_string();
        let measured = plan.count(&schema);
        total.bytes += measured.bytes;
        total.min += measured.min;
        total.max += measured.max;
        evidence.push(ToolSize {
            name: name.to_owned(),
            schema_bytes: measured.bytes,
        });
        hashes.push(content_hash(schema.as_bytes()));
    }
    evidence.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then(a.schema_bytes.cmp(&b.schema_bytes))
    });
    hashes.sort_unstable();
    Ok((evidence, total, content_hash(hashes.concat().as_bytes())))
}

fn local_env(layout: &Layout, server: &McpServerDef) -> Vec<(String, String)> {
    let secrets = McpSecrets::read(layout).unwrap_or_default();
    server
        .env
        .iter()
        .flatten()
        .filter_map(|(key, reference)| {
            let name = reference
                .strip_prefix("${")
                .and_then(|name| name.strip_suffix('}'))
                .unwrap_or(reference);
            let value = secrets
                .get(name)
                .map(str::to_owned)
                .or_else(|| std::env::var(name).ok())?;
            Some((key.clone(), value))
        })
        .collect()
}

pub(super) fn connect(
    layout: &Layout,
    server: &McpServerDef,
    env: &[(String, String)],
    bearer: Option<&str>,
    timeout: Duration,
) -> Result<Vec<Value>, mcp_catalog::Error> {
    let failed = mcp_catalog::Error::Failed;
    match server.transport().map_err(|_| failed)? {
        McpTransport::Http => {
            mcp_catalog::http(server.url.as_deref().ok_or(failed)?, timeout, bearer)
        }
        McpTransport::Local => mcp_catalog::local(
            layout.root().as_std_path(),
            server.command.as_deref().ok_or(failed)?,
            server.args.as_deref().unwrap_or_default(),
            env,
            timeout,
        ),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/context/catalog.rs"]
mod tests;
