//! A bounded MCP client over stdio and Streamable HTTP. It lists a server's
//! tools for the opt-in `ivar context inspect --live-mcp`, and calls one tool
//! for a feature planned in Linear.

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const MAX_RESPONSE: u64 = 4 * 1024 * 1024;
const MAX_PAGES: usize = 32;
const PROTOCOL: &str = "2025-03-26";
/// How long a server's group gets after TERM before KILL.
const STOP_GRACE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Error {
    Failed,
    Timeout,
    /// HTTP 401 or 403: the server wants a login it did not get.
    Unauthorized,
    /// The server answered the request with this JSON-RPC error code.
    Rpc(i64),
}

type Result<T> = std::result::Result<T, Error>;

pub(crate) fn local(
    cwd: &Path,
    command: &str,
    args: &[String],
    env: &[(String, String)],
    timeout: Duration,
) -> Result<Vec<Value>> {
    let deadline = Instant::now() + timeout;
    let mut spawn = Command::new(command);
    // The server works in the hall, not in the repository of a git hook.
    for name in crate::infra::proc::Command::HOOK_REPOSITORY {
        spawn.env_remove(name);
    }
    spawn
        .args(args)
        .envs(env.iter().map(|(key, value)| (key, value)))
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // Its own group, so a wrapper (`npx`, `uvx`) and the server it starts stop together.
    #[cfg(target_os = "linux")]
    std::os::unix::process::CommandExt::process_group(&mut spawn, 0);
    let mut child = spawn.spawn().map_err(|_| Error::Failed)?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let (send, receive) = mpsc::channel();
    let worker = std::thread::Builder::new().spawn(move || {
        let result = match (stdin, stdout) {
            (Some(input), Some(output)) => stdio(input, BufReader::new(output)),
            _ => Err(Error::Failed),
        };
        let _ = send.send(result);
    });
    let result = worker.map_err(|_| Error::Failed).and_then(|_| {
        receive
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .map_err(|err| match err {
                mpsc::RecvTimeoutError::Timeout => Error::Timeout,
                mpsc::RecvTimeoutError::Disconnected => Error::Failed,
            })?
    });
    if cfg!(target_os = "linux") {
        crate::infra::proc::stop_group(child.id(), STOP_GRACE);
    } else {
        let _ = child.kill();
    }
    let _ = child.wait();
    result
}

fn stdio(mut input: impl Write, mut output: impl BufRead) -> Result<Vec<Value>> {
    catalog(|request| {
        writeln!(input, "{request}").map_err(|_| Error::Failed)?;
        input.flush().map_err(|_| Error::Failed)?;
        if let Some(id) = request.get("id") {
            read_response(&mut output, id, false)
        } else {
            Ok(Value::Null)
        }
    })
}

pub(crate) fn http(url: &str, timeout: Duration, bearer: Option<&str>) -> Result<Vec<Value>> {
    catalog(exchange(url, timeout, bearer))
}

/// Open a session on `url`, call `tool` once and return the call's `result`.
/// `timeout` covers the whole exchange.
pub(crate) fn call(
    url: &str,
    timeout: Duration,
    bearer: Option<&str>,
    tool: &str,
    arguments: &Value,
) -> Result<Value> {
    let mut request = exchange(url, timeout, bearer);
    handshake(&mut request)?;
    request(json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": tool, "arguments": arguments }
    }))
}

/// One Streamable HTTP session: each call sends a message and waits for its
/// answer, if it has one.
fn exchange(
    url: &str,
    timeout: Duration,
    bearer: Option<&str>,
) -> impl FnMut(Value) -> Result<Value> {
    let deadline = Instant::now() + timeout;
    let mut session = None;
    let mut protocol = PROTOCOL.to_owned();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .max_redirects(0)
        .build()
        .into();
    move |request| {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(Error::Timeout);
        }
        let mut post = agent
            .post(url)
            .config()
            .timeout_global(Some(remaining))
            .build()
            .header("Accept", "application/json, text/event-stream")
            .header("Content-Type", "application/json")
            .header("MCP-Protocol-Version", &protocol);
        if let Some(session) = &session {
            post = post.header("Mcp-Session-Id", session);
        }
        if let Some(token) = bearer {
            post = post.header("Authorization", &format!("Bearer {token}"));
        }
        let mut response = post
            .send(request.to_string().as_str())
            .map_err(|err| match err {
                ureq::Error::Timeout(_) => Error::Timeout,
                ureq::Error::StatusCode(401 | 403) => Error::Unauthorized,
                _ => Error::Failed,
            })?;
        if !response.status().is_success() {
            return Err(Error::Failed);
        }
        let initialize = request.get("method").and_then(Value::as_str) == Some("initialize");
        if initialize {
            session = response.headers().get("Mcp-Session-Id").cloned();
        }
        let Some(id) = request.get("id") else {
            return Ok(Value::Null);
        };
        let result = http_result(&mut response, id)?;
        if initialize {
            result
                .get("protocolVersion")
                .and_then(Value::as_str)
                .ok_or(Error::Failed)?
                .clone_into(&mut protocol);
        }
        Ok(result)
    }
}

fn http_result(response: &mut ureq::http::Response<ureq::Body>, id: &Value) -> Result<Value> {
    let sse = response
        .headers()
        .get("Content-Type")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"));
    let reader = response.body_mut().as_reader();
    if sse {
        return read_response(&mut BufReader::new(reader), id, true);
    }
    let mut bytes = Vec::new();
    reader
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut bytes)
        .map_err(|err| io_error(&err))?;
    if bytes.len() as u64 > MAX_RESPONSE {
        return Err(Error::Failed);
    }
    let message: Value = serde_json::from_slice(&bytes).map_err(|_| Error::Failed)?;
    rpc_result(message, id).ok_or(Error::Failed)?
}

fn io_error(err: &std::io::Error) -> Error {
    if err.kind() == std::io::ErrorKind::TimedOut
        || matches!(
            err.get_ref()
                .and_then(|err| err.downcast_ref::<ureq::Error>()),
            Some(ureq::Error::Timeout(_))
        )
    {
        Error::Timeout
    } else {
        Error::Failed
    }
}

fn read_response(input: &mut impl BufRead, id: &Value, sse: bool) -> Result<Value> {
    let mut input = input.take(MAX_RESPONSE);
    let mut line = String::new();
    let mut event = String::new();
    while input.read_line(&mut line).map_err(|err| io_error(&err))? != 0 {
        let text = line.trim_end_matches(['\r', '\n']);
        let message = if !sse {
            serde_json::from_str(text).ok()
        } else if let Some(data) = text.strip_prefix("data:") {
            event.push_str(data.strip_prefix(' ').unwrap_or(data));
            event.push('\n');
            None
        } else if text.is_empty() {
            serde_json::from_str(event.trim()).ok()
        } else {
            line.clear();
            continue;
        };
        if let Some(result) = message.and_then(|message| rpc_result(message, id)) {
            return result;
        }
        if text.is_empty() {
            event.clear();
        }
        line.clear();
    }
    Err(Error::Failed)
}

fn rpc_result(mut message: Value, id: &Value) -> Option<Result<Value>> {
    (message.get("id") == Some(id)).then(|| {
        if let Some(error) = message.get("error") {
            let code = error.get("code").and_then(Value::as_i64);
            return Err(code.map_or(Error::Failed, Error::Rpc));
        }
        message
            .get_mut("result")
            .map(Value::take)
            .ok_or(Error::Failed)
    })
}

fn handshake(request: &mut impl FnMut(Value) -> Result<Value>) -> Result<()> {
    request(json!({
        "jsonrpc": "2.0", "id": 0, "method": "initialize",
        "params": {
            "protocolVersion": PROTOCOL, "capabilities": {},
            "clientInfo": { "name": "ivar", "version": env!("CARGO_PKG_VERSION") }
        }
    }))?;
    request(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))?;
    Ok(())
}

fn catalog(mut request: impl FnMut(Value) -> Result<Value>) -> Result<Vec<Value>> {
    handshake(&mut request)?;

    let mut tools = Vec::new();
    let mut cursors = HashSet::new();
    let mut params = json!({});
    for id in 1..=MAX_PAGES {
        let mut page = request(json!({
            "jsonrpc": "2.0", "id": id, "method": "tools/list", "params": params
        }))?;
        let Some(Value::Array(listed)) = page.get_mut("tools").map(Value::take) else {
            return Err(Error::Failed);
        };
        tools.extend(listed);
        let Some(cursor) = page.get("nextCursor") else {
            return Ok(tools);
        };
        let cursor = cursor.as_str().ok_or(Error::Failed)?;
        if !cursors.insert(cursor.to_owned()) {
            return Err(Error::Failed);
        }
        params = json!({"cursor": cursor});
    }
    Err(Error::Failed)
}

#[cfg(test)]
#[path = "../../tests/unit/infra/mcp_catalog.rs"]
mod tests;
