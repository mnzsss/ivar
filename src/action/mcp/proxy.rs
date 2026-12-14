//! `ivar mcp proxy <server>`: newline-delimited JSON-RPC on stdin and stdout,
//! forwarded to the server over Streamable HTTP with the hall's token.
//!
//! stdout is the protocol: every line written there is a JSON-RPC message.

use std::io::{BufRead, BufReader, Read, Write};
use std::ops::ControlFlow;
use std::sync::{Mutex, PoisonError, mpsc};

use serde_json::{Value, json};

use self::send::Session;
use crate::action::{Ctx, discover_hall, read_manifest};
use crate::error::{Failure, FixAction};
use crate::infra::clock;
use crate::infra::mcp_upstream::{HttpUpstream, McpUpstream, UpstreamResponse};
use crate::infra::oauth::{self, Tokens};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::mcp_tokens::{self, McpToken};

mod send;
mod stdin;

pub trait TokenSource {
    /// The access token to send. `rejected` is one the server just answered
    /// 401 to, and is not returned again.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] when the stored token cannot be read or renewed.
    fn token(&self, rejected: Option<&str>) -> Result<Option<String>, Failure>;
}

struct Proxy<'a, W> {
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
    let proxy = Proxy {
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
        match self.post_authorised(message, body) {
            Ok(response) => self.relay(response, message, id, gate),
            Err(reason) => self.fail(id, &reason),
        }
    }

    fn relay(
        &self,
        response: UpstreamResponse,
        message: &Value,
        id: Option<&Value>,
        gate: mpsc::Sender<()>,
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
                }
                _ => self.fail(id, &self.http_error(response.status)),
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
            answered |= reply.get("method").is_none() && reply.get("id") == id;
            self.write(&line);
            if answered {
                drop(gate.take());
            }
            ControlFlow::Continue(())
        });
        if !answered {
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

struct HallTokens<'a> {
    layout: &'a Layout,
    server: &'a str,
    /// The `url` `ivar.json` declares: a token issued for another one is not sent.
    url: &'a str,
}

impl TokenSource for HallTokens<'_> {
    fn token(&self, rejected: Option<&str>) -> Result<Option<String>, Failure> {
        let now_s = clock::now_epoch_secs() as f64;
        mcp_tokens::usable_access_token(
            self.layout,
            self.server,
            self.url,
            rejected,
            now_s,
            &refresh,
        )
    }
}

fn refresh(token: &McpToken) -> Result<Tokens, Failure> {
    let Some(refresh_token) = token.refresh_token.as_deref() else {
        return Err(Failure::failed(
            "mcp_proxy.no_refresh_token",
            "the stored token has no refresh token",
        ));
    };
    oauth::refresh_tokens(
        &token.token_endpoint,
        refresh_token,
        &token.client_id,
        token.client_secret.as_deref(),
        token.auth_mode,
        token.resource.as_deref(),
    )
}

/// Serve `server` on this process's stdin and stdout until stdin closes, then
/// give the replies in flight [`stdin::GRACE`] to arrive.
pub(crate) fn proxy(ctx: &Ctx, server: &str) -> Result<(), Failure> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let url = manifest
        .mcp_servers()
        .iter()
        .find(|declared| declared.name == server && declared.is_proxied())
        .and_then(|declared| declared.url.clone())
        .ok_or_else(|| not_proxied(&manifest, server))?;
    let server = server.to_owned();
    let (events, received) = mpsc::channel();
    let input = BufReader::new(stdin::watch(std::io::stdin(), events.clone()));
    // Not joined: returning ends the process, and a stream still open with it.
    std::thread::spawn(move || {
        let tokens = HallTokens {
            layout: &layout,
            server: &server,
            url: &url,
        };
        let upstream = HttpUpstream::new(&url);
        let served = serve(input, std::io::stdout(), &upstream, &tokens, &server);
        let _ = events.send(stdin::Event::Served(served));
    });
    stdin::wait(&received, stdin::GRACE)
}

fn not_proxied(manifest: &Manifest, server: &str) -> Failure {
    let proxied: Vec<&str> = manifest
        .mcp_servers()
        .iter()
        .filter(|declared| declared.is_proxied())
        .map(|declared| declared.name.as_str())
        .collect();
    let known = if proxied.is_empty() {
        "(none)".to_owned()
    } else {
        proxied.join(", ")
    };
    Failure::blocked(
        "mcp_proxy.not_proxied",
        format!("`{server}` is not a proxied MCP server"),
    )
    .expected(format!("one of the proxied servers: {known}"))
    .actual(format!(
        "`{server}` is not declared with a `url` and an `oauth` block"
    ))
    .fix(FixAction::safe(
        "mcp.auth",
        "Run `ivar mcp auth <server>` on a declared HTTP server; the login records its `oauth` block.",
    ))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/mcp/proxy.rs"]
mod tests;
