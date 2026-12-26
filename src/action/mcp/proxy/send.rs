//! Sending one message upstream: the token and its one retry, the headers, and
//! the session a legacy server opens and may forget.

use std::io::Write;
use std::ops::ControlFlow;
use std::sync::{MutexGuard, PoisonError};

use serde_json::Value;

use super::{Proxy, for_each_reply, method, protocol_version};
use crate::infra::mcp_upstream::UpstreamResponse;

const VERSION_META: &str = "io.modelcontextprotocol/protocolVersion";
const INITIALIZED: &str = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;

/// What the `initialize` handshake established; empty for the stateless protocol.
#[derive(Default)]
pub(super) struct Session {
    pub(super) id: Option<String>,
    pub(super) protocol_version: Option<String>,
    /// The last `initialize` line, replayed when the server forgets the session.
    pub(super) initialize: Option<String>,
    /// Whether `notifications/initialized` followed it.
    pub(super) initialized: bool,
}

/// Why a request got no response, and whether it reached the server.
pub(super) struct Reason {
    pub(super) message: String,
    /// `false` when nothing was sent: no usable token, so nothing is known of
    /// the server.
    pub(super) reached: bool,
}

impl Reason {
    fn unsent(message: String) -> Self {
        Self {
            message,
            reached: false,
        }
    }
}

impl From<String> for Reason {
    fn from(message: String) -> Self {
        Self {
            message,
            reached: true,
        }
    }
}

/// A response and what its request carried.
struct Sent {
    response: UpstreamResponse,
    /// `None` for a server that needs no login and has none.
    token: Option<String>,
    session_id: Option<String>,
}

impl<W: Write + Send> Proxy<'_, W> {
    /// One request, repeated once in a new session when a legacy server answers
    /// 404 to the session it carried.
    pub(super) fn post_authorised(
        &self,
        message: &Value,
        body: &str,
    ) -> Result<UpstreamResponse, Reason> {
        let sent = self.post_with_token(message, body)?;
        let lost = sent
            .session_id
            .filter(|_| sent.response.status == 404 && stateless_version(message).is_none());
        let Some(lost) = lost else {
            return Ok(sent.response);
        };
        self.reopen(&lost, sent.token.as_deref())?;
        let response = self.post_with_token(message, body)?.response;
        if response.status == 404 {
            return Err(self.http_error(404).into());
        }
        Ok(response)
    }

    /// One request, repeated once with a newer token when the server answers 401.
    fn post_with_token(&self, message: &Value, body: &str) -> Result<Sent, Reason> {
        let first = self.token(None)?;
        let sent = self.post(message, body, first)?;
        if sent.response.status != 401 {
            return Ok(sent);
        }
        let Some(rejected) = &sent.token else {
            return Err(self.login_needed().into());
        };
        let second = self.token(Some(rejected))?;
        let sent = self.post(message, body, second)?;
        if sent.response.status == 401 {
            // The retry carried no token, so none was renewed.
            if sent.token.is_none() {
                return Err(self.login_needed().into());
            }
            // The stored token still reads `authenticated`, so only `--force` logs in.
            return Err(format!(
                "the MCP server `{0}` rejected a token that was just renewed: run `ivar mcp auth {0} --force`",
                self.server
            )
            .into());
        }
        Ok(sent)
    }

    /// Replay the handshake, unless another request already replaced `lost`.
    /// Nothing of it reaches stdout: the harness has its `initialize` answer.
    fn reopen(&self, lost: &str, token: Option<&str>) -> Result<(), String> {
        let _reopening = self
            .reopening
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let (initialize, initialized) = {
            let session = self.session();
            if session.id.as_deref() != Some(lost) {
                return Ok(());
            }
            (session.initialize.clone(), session.initialized)
        };
        let Some(initialize) = initialize else {
            return Err(self.http_error(404));
        };
        // Kept apart until the handshake is over, so no other request uses a
        // session the server is not ready to serve.
        let mut fresh = Session::default();
        let response = self.send(&request_headers(&Value::Null, &fresh, token), &initialize)?;
        if !(200..300).contains(&response.status) {
            return Err(self.http_error(response.status));
        }
        fresh.id.clone_from(&response.session_id);
        // The stream may stay open after the reply, so reading stops there.
        for_each_reply(response, |reply, _| {
            if reply.get("method").is_some() {
                return ControlFlow::Continue(());
            }
            fresh.protocol_version = protocol_version(&reply).map(str::to_owned);
            ControlFlow::Break(())
        });
        if initialized {
            self.send(&request_headers(&Value::Null, &fresh, token), INITIALIZED)?;
        }
        let mut session = self.session();
        session.id = fresh.id;
        session.protocol_version = fresh.protocol_version;
        Ok(())
    }

    /// The token to send, or `None` for a server that needs no login: it
    /// is sent no `Authorization` header.
    fn token(&self, rejected: Option<&str>) -> Result<Option<String>, Reason> {
        match self.tokens.token(rejected) {
            Ok(Some(token)) => Ok(Some(token)),
            Ok(None) if !self.tokens.login_required() => Ok(None),
            Ok(None) => Err(Reason::unsent(self.login_needed())),
            // No retry can succeed, and only `--force` replaces the stored address.
            Err(failure) if failure.code == "mcp_oauth.endpoint_refused" => {
                Err(Reason::unsent(format!(
                    "could not renew the token for `{0}` ({1}: {2}): run `ivar mcp auth {0} --force`",
                    self.server, failure.code, failure.what
                )))
            }
            // Not a missing login: the stored token was left as it was.
            Err(failure) => Err(Reason::unsent(format!(
                "could not obtain or renew the token for `{0}` ({1}: {2}): the next request tries again; if it keeps failing, run `ivar mcp auth {0} --force`",
                self.server, failure.code, failure.what
            ))),
        }
    }

    fn login_needed(&self) -> String {
        let login = format!(
            "no usable token for `{0}`: run `ivar mcp auth {0}`",
            self.server
        );
        // With no declared login, nothing says whether it wants one or a key.
        if self.tokens.login_required() {
            login
        } else {
            format!("{login} or `ivar mcp auth {} --token-stdin`", self.server)
        }
    }

    pub(super) fn http_error(&self, status: u16) -> String {
        format!("the MCP server `{}` answered HTTP {status}", self.server)
    }

    fn post(&self, message: &Value, body: &str, token: Option<String>) -> Result<Sent, Reason> {
        // The session is not held locked across the network call.
        let (headers, session_id) = {
            let session = self.session();
            (
                request_headers(message, &session, token.as_deref()),
                session.id.clone(),
            )
        };
        let response = self.send(&headers, body)?;
        Ok(Sent {
            response,
            token,
            session_id,
        })
    }

    fn send(&self, headers: &[(String, String)], body: &str) -> Result<UpstreamResponse, String> {
        self.upstream
            .post(headers, body)
            .map_err(|failure| failure.what)
    }

    pub(super) fn session(&self) -> MutexGuard<'_, Session> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn header(name: &str, value: &str) -> (String, String) {
    (name.to_owned(), value.to_owned())
}

fn request_headers(
    message: &Value,
    session: &Session,
    token: Option<&str>,
) -> Vec<(String, String)> {
    let mut headers = vec![
        header("Content-Type", "application/json"),
        header("Accept", "application/json, text/event-stream"),
    ];
    if let Some(token) = token {
        headers.push(header("Authorization", &format!("Bearer {token}")));
    }
    if let Some(id) = &session.id {
        headers.push(header("Mcp-Session-Id", id));
    }
    let params = message.get("params");
    if let Some(version) = stateless_version(message) {
        headers.push(header("MCP-Protocol-Version", version));
        if let Some(method) = method(message) {
            headers.push(header("Mcp-Method", method));
        }
        let name = params
            .and_then(|params| params.get("name").or_else(|| params.get("uri")))
            .and_then(Value::as_str);
        if let Some(name) = name {
            headers.push(header("Mcp-Name", name));
        }
    } else if let Some(version) = &session.protocol_version {
        headers.push(header("MCP-Protocol-Version", version));
    }
    headers
}

/// The protocol version a stateless request declares in its own body.
fn stateless_version(message: &Value) -> Option<&str> {
    message
        .get("params")?
        .get("_meta")?
        .get(VERSION_META)?
        .as_str()
}
