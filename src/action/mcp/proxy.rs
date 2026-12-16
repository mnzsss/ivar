//! `ivar mcp proxy <server>`: newline-delimited JSON-RPC on stdin and stdout,
//! forwarded to the server over Streamable HTTP with the hall's token.
//!
//! stdout is the protocol: every line written there is a JSON-RPC message.

use std::io::{BufRead, BufReader, Read, Write};
use std::ops::ControlFlow;
use std::sync::{Mutex, PoisonError, mpsc};

use serde_json::{Value, json};

use self::send::Session;
use crate::error::Failure;
use crate::infra::mcp_upstream::{McpUpstream, UpstreamResponse};
use crate::store::mcp_health::HealthOutcome;

mod hall;
mod send;
mod stdin;
mod stdio;

pub(crate) use hall::{proxy, refresh};

pub trait TokenSource {
    /// The access token to send. `rejected` is one the server just answered
    /// 401 to, and is not returned again.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] when the stored token cannot be read or renewed.
    fn token(&self, rejected: Option<&str>) -> Result<Option<String>, Failure>;

    /// Whether a request without a token is the login error. A server that
    /// declares no login is relayed with no `Authorization` header instead.
    fn login_required(&self) -> bool {
        true
    }
}

/// Where the outcome of a `tools/call` goes. Nothing it does reaches stdout.
pub trait HealthSink {
    /// The login generation now: `Some(None)` for none, `None` when none can
    /// be trusted, and then no outcome is kept.
    fn generation(&self) -> Option<Option<String>>;

    /// Keep `outcome`, seen under `generation`. A failure to keep it is the
    /// sink's to swallow.
    fn record(&self, generation: Option<String>, outcome: HealthOutcome);
}

struct Proxy<'a, W> {
    health: Option<&'a (dyn HealthSink + Sync)>,
    upstream: &'a (dyn McpUpstream + Sync),
    tokens: &'a (dyn TokenSource + Sync),
    server: &'a str,
    session: Mutex<Session>,
    /// Held while a session is reopened, so one loss is replayed once.
    reopening: Mutex<()>,
    output: Mutex<W>,
}

/// Forward every message of `input` to `upstream` until `input` ends.
///
/// # Errors
///
/// Returns [`Failure`] when `input` cannot be read.
// ponytail: one thread per in-flight request, unbounded; a harness keeps few open.
pub fn serve<R: std::io::BufRead, W: std::io::Write + Send>(
    input: R,
    output: W,
    upstream: &(dyn McpUpstream + Sync),
    tokens: &(dyn TokenSource + Sync),
    server: &str,
) -> Result<(), Failure> {
    serve_with_health(input, output, upstream, tokens, server, None)
}

/// [`serve`], also telling `health` how each `tools/call` ended.
///
/// # Errors
///
/// Returns [`Failure`] when `input` cannot be read.
pub fn serve_with_health<R: std::io::BufRead, W: std::io::Write + Send>(
    input: R,
    output: W,
    upstream: &(dyn McpUpstream + Sync),
    tokens: &(dyn TokenSource + Sync),
    server: &str,
    health: Option<&(dyn HealthSink + Sync)>,
) -> Result<(), Failure> {
    let proxy = Proxy {
        health,
        upstream,
        tokens,
        server,
        session: Mutex::default(),
        reopening: Mutex::default(),
        output: Mutex::new(output),
    };
    std::thread::scope(|scope| {
        for line in input.split(b'\n') {
            let line = line.map_err(|error| {
                Failure::failed(
                    "mcp_proxy.read_failed",
                    format!("cannot read stdin: {error}"),
                )
            })?;
            if line.trim_ascii().is_empty() {
                continue;
            }
            let parsed = std::str::from_utf8(&line).ok().and_then(|text| {
                let text = text.trim();
                Some((serde_json::from_str::<Value>(text).ok()?, text.to_owned()))
            });
            let Some((message, text)) = parsed else {
                proxy.error(
                    &Value::Null,
                    -32700,
                    "parse error: a line on stdin is not JSON",
                );
                continue;
            };
            // Later messages need the session the handshake opens, so stdin
            // waits until `gate` is dropped: at the reply, not at the end of
            // a stream the server may keep open.
            let handshake = matches!(
                method(&message),
                Some("initialize" | "notifications/initialized")
            );
            let (gate, opened) = mpsc::channel::<()>();
            let proxy = &proxy;
            scope.spawn(move || proxy.forward(&message, &text, gate));
            if handshake {
                // Nothing is ever sent: the error on drop is the signal.
                let _ = opened.recv();
            }
        }
        Ok(())
    })
}

impl<W: Write + Send> Proxy<'_, W> {
    fn forward(&self, message: &Value, body: &str, gate: mpsc::Sender<()>) {
        if method(message) == Some("initialize") {
            *self.session() = Session {
                initialize: Some(body.to_owned()),
                ..Session::default()
            };
        }
        // A request has a method and an id; only it is owed an answer.
        let id = message.get("method").and(message.get("id"));
        let watch = self.watch(message, id);
        match self.post_authorised(message, body) {
            Ok(response) => self.relay(response, message, id, gate, watch.as_ref()),
            Err(reason) => {
                // A refusal before anything was sent says nothing of the server.
                if reason.reached {
                    self.note(watch.as_ref(), HealthOutcome::Failure);
                }
                self.fail(id, &reason.message);
            }
        }
    }

    /// The generation a `tools/call` request starts under, when its outcome
    /// is to be kept: it has a string or number id, and a sink trusts the login.
    fn watch(&self, message: &Value, id: Option<&Value>) -> Option<Option<String>> {
        let health = self.health?;
        let counted = method(message) == Some("tools/call")
            && id.is_some_and(|id| id.is_string() || id.is_number());
        if counted { health.generation() } else { None }
    }

    /// Keep `outcome` unless the login changed or went away during the call.
    fn note(&self, watch: Option<&Option<String>>, outcome: HealthOutcome) {
        let (Some(health), Some(before)) = (self.health, watch) else {
            return;
        };
        if health.generation().as_ref() == Some(before) {
            health.record(before.clone(), outcome);
        }
    }

    fn relay(
        &self,
        response: UpstreamResponse,
        message: &Value,
        id: Option<&Value>,
        gate: mpsc::Sender<()>,
        watch: Option<&Option<String>>,
    ) {
        if let Some(session_id) = &response.session_id {
            self.session().id = Some(session_id.clone());
        }
        if !(200..300).contains(&response.status) {
            match json_rpc(&read_all(response.body)) {
                Some((mut reply, _))
                    if (400..500).contains(&response.status) && is_error(&reply) =>
                {
                    // The server may answer with `id: null`, and the harness
                    // waits for the request's id.
                    if let (Some(id), Some(fields)) = (id, reply.as_object_mut()) {
                        fields.insert("id".to_owned(), id.clone());
                        self.write(&reply.to_string());
                    }
                    self.note(watch, HealthOutcome::Failure);
                }
                _ => {
                    self.note(watch, HealthOutcome::Failure);
                    self.fail(id, &self.http_error(response.status));
                }
            }
            return;
        }
        if method(message) == Some("notifications/initialized") {
            self.session().initialized = true;
        }
        // A notification is owed no reply, so the response head is enough.
        let mut gate = id.is_some().then_some(gate);
        let initialize = method(message) == Some("initialize");
        let mut answered = false;
        for_each_reply(response, |reply, line| {
            if initialize && let Some(version) = protocol_version(&reply) {
                self.session().protocol_version = Some(version.to_owned());
            }
            let terminal = reply.get("method").is_none() && reply.get("id") == id;
            self.write(&line);
            if terminal && !answered {
                // Only the first response counts, once.
                if let Some(outcome) = outcome(&reply) {
                    self.note(watch, outcome);
                }
            }
            answered |= terminal;
            if answered {
                drop(gate.take());
            }
            ControlFlow::Continue(())
        });
        if !answered {
            self.note(watch, HealthOutcome::Failure);
            self.fail(
                id,
                &format!(
                    "the MCP server `{}` closed the response without answering",
                    self.server
                ),
            );
        }
    }

    /// A notification has nobody waiting, so only a request is answered.
    fn fail(&self, id: Option<&Value>, message: &str) {
        if let Some(id) = id {
            self.error(id, -32000, message);
        }
    }

    fn error(&self, id: &Value, code: i32, message: &str) {
        self.write(
            &json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
                .to_string(),
        );
    }

    fn write(&self, line: &str) {
        let mut output = self.output.lock().unwrap_or_else(PoisonError::into_inner);
        // A failed write means the harness is gone, and stdin ends with it.
        let _ = writeln!(output, "{line}").and_then(|()| output.flush());
    }
}

fn method(message: &Value) -> Option<&str> {
    message.get("method").and_then(Value::as_str)
}

/// The protocol version an `initialize` reply settles on.
fn protocol_version(reply: &Value) -> Option<&str> {
    reply.get("result")?.get("protocolVersion")?.as_str()
}

/// Call `deliver` with each JSON-RPC message of `response`, as each one
/// arrives, until it breaks.
fn for_each_reply(
    response: UpstreamResponse,
    mut deliver: impl FnMut(Value, String) -> ControlFlow<()>,
) {
    let mut message = |text: &str| match json_rpc(text) {
        Some((reply, line)) => deliver(reply, line),
        None => ControlFlow::Continue(()),
    };
    if response
        .content_type
        .is_some_and(|kind| kind.starts_with("text/event-stream"))
    {
        for_each_event(BufReader::new(response.body), message);
    } else {
        // The whole body is one message, so there is nothing left to stop.
        let _ = message(&read_all(response.body));
    }
}

/// `text` as one JSON-RPC message on one line. Line breaks are legal JSON only
/// between tokens, so turning them into spaces keeps the message as sent.
// ponytail: no batches; none of the five harnesses sends one.
fn json_rpc(text: &str) -> Option<(Value, String)> {
    let value: Value = serde_json::from_str(text).ok()?;
    if value.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return None;
    }
    Some((value, text.trim().replace(['\r', '\n'], " ")))
}

/// How a terminal response to a `tools/call` ended: a failure for a JSON-RPC
/// error or `result.isError: true`, a success for a `result`, and `None` for
/// anything ambiguous.
fn outcome(reply: &Value) -> Option<HealthOutcome> {
    match (reply.get("result"), reply.get("error")) {
        (None, Some(error)) if error.is_object() => Some(HealthOutcome::Failure),
        (Some(result), None) if result.is_object() => {
            let tool_error = result.get("isError").and_then(Value::as_bool);
            Some(if tool_error == Some(true) {
                HealthOutcome::Failure
            } else {
                HealthOutcome::Success
            })
        }
        _ => None,
    }
}

fn is_error(reply: &Value) -> bool {
    reply
        .get("error")
        .and_then(|error| error.get("code"))
        .is_some()
}

fn read_all(mut body: impl Read) -> String {
    let mut text = String::new();
    // A body cut short is not JSON, so it is handled like any other bad body.
    let _ = body.read_to_string(&mut text);
    text
}

/// Call `event` with each event's `data:` lines joined, as each event ends,
/// until it breaks.
fn for_each_event(reader: impl BufRead, mut event: impl FnMut(&str) -> ControlFlow<()>) {
    let mut data: Vec<String> = Vec::new();
    for line in reader.lines().map_while(Result::ok) {
        if let Some(rest) = line.strip_prefix("data:") {
            data.push(rest.strip_prefix(' ').unwrap_or(rest).to_owned());
        } else if line.is_empty() && !data.is_empty() {
            if event(&data.join("\n")).is_break() {
                return;
            }
            data.clear();
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/mcp/proxy.rs"]
mod tests;
