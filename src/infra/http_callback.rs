//! Temporary loopback HTTP listener for the OAuth callback (`R-CALLBACK`).
//!
//! Figma's authorization-code flow redirects the browser to a local URL
//! carrying the `code` and `state` query parameters. This module owns that
//! transient listener. It binds `127.0.0.1:19876` by default, ignores unrelated
//! paths, accepts one `GET /callback`, validates `state`, and yields the authorization code.
//!
//! # Design
//!
//! - No async runtime, no HTTP framework — `std::net::TcpListener` on a
//!   worker thread.
//! - Bounded input (8 KiB read limit) to reject oversized requests.
//! - Accepted sockets are restored to blocking mode with a read/write timeout
//!   to prevent slow or hostile clients from pinning the worker thread.
//! - `Drop` signals the worker to stop and closes the listener so the
//!   port is released immediately.
//! - `wait()` consumes `self`, so the caller cannot accidentally use the
//!   server after the one-shot flow completes.
//!
//! # Secrets
//!
//! `AuthorizationCode` redacts its value in `Debug`. The HTTP response body
//! never contains the authorization code, state, or PKCE verifier.
//! Failures never carry these values in their `actual` field.

mod loopback;
mod percent;

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use self::loopback::loopback_unavailable;
use self::percent::url_decode;
use crate::error::Failure;

/// Default OAuth callback port used by [`OAUTH_REDIRECT_URI`].
pub const OAUTH_CALLBACK_PORT: u16 = 19876;

/// The redirect URI the listener above answers on — the one address a
/// provider config or a client registration must name for the exchange to
/// come back here.
///
/// The path (`/callback`) is the remote host's requirement, not OpenCode's
/// own default (`/mcp/oauth/callback`) — Figma's registration endpoint
/// returns `400 invalid_redirect_uri` for anything else (measured
/// 2026-08-26; see `plans/ivar-mcp-auth/analysis.md`). The port is
/// [`OAUTH_CALLBACK_PORT`], which is also OpenCode's own default callback port;
/// setting `oauth.redirectUri` overrides both OpenCode's callback server and
/// its authorize request, so one shared constant is what reconciles them
/// rather than leaving three copies to disagree.
pub const OAUTH_REDIRECT_URI: &str = "http://127.0.0.1:19876/callback";

/// The `client_id` ivar presents to authorization servers that accept a
/// Client ID Metadata Document. `ivar.run` serves the document at this URL
/// (valhalla `apps/heimdall/app/oauth/client-metadata.json/route.ts`), and its
/// `redirect_uris` must list [`OAUTH_REDIRECT_URI`]; changing either breaks
/// every installed ivar.
pub const CIMD_CLIENT_ID: &str = "https://ivar.run/oauth/client-metadata.json";

/// Maximum bytes to read from a single HTTP request (request line + headers).
const MAX_READ: usize = 8192;

/// Timeout for reading/writing on the callback socket.
const READ_TIMEOUT: Duration = Duration::from_secs(5);

/// An authorization code yielded by the callback listener. The value is
/// redacted from `Debug` to prevent leaks.
#[derive(Clone, PartialEq, Eq)]
pub struct AuthorizationCode(pub String);

enum Handled {
    Ignored,
    Done(Result<AuthorizationCode, Failure>),
}

impl std::fmt::Debug for AuthorizationCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AuthorizationCode(<redacted>)")
    }
}

/// A one-shot loopback HTTP listener for the OAuth callback.
///
/// Bind it, print [`authorization_callback_url`](Self::authorization_callback_url)
/// for the user, then [`wait`](Self::wait) for the result.
pub struct CallbackServer {
    listeners: Vec<TcpListener>,
    shutdown: Arc<AtomicBool>,
    receiver: mpsc::Receiver<Result<AuthorizationCode, Failure>>,
    worker: Option<thread::JoinHandle<()>>,
    addr: std::net::SocketAddr,
}

impl std::fmt::Debug for CallbackServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallbackServer")
            .field("addr", &self.addr)
            .finish_non_exhaustive()
    }
}

impl CallbackServer {
    /// Bind to `127.0.0.1:<port>` for a client with a specific loopback port.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the listener cannot be bound or initialized.
    pub fn bind_port(expected_state: &str, timeout: Duration, port: u16) -> Result<Self, Failure> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let listener = TcpListener::bind(addr).map_err(|error| Self::bind_failure(addr, &error))?;
        Self::start(expected_state, timeout, vec![listener])
    }

    /// Bind the same port on both IPv4 and IPv6 loopback where available.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if neither family is available, an available
    /// loopback port is occupied, or a listener cannot be initialized.
    pub fn bind_localhost(
        expected_state: &str,
        timeout: Duration,
        port: u16,
    ) -> Result<Self, Failure> {
        let mut listeners = Vec::new();
        let ipv4 = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let port = match TcpListener::bind(ipv4) {
            Ok(listener) => {
                let port = Self::listener_addr(&listener)?.port();
                listeners.push(listener);
                port
            }
            Err(error) if loopback_unavailable(&error) => port,
            Err(error) => return Err(Self::bind_failure(ipv4, &error)),
        };
        let ipv6 = SocketAddr::from((Ipv6Addr::LOCALHOST, port));
        match TcpListener::bind(ipv6) {
            Ok(listener) => listeners.push(listener),
            Err(error) if !listeners.is_empty() && loopback_unavailable(&error) => {}
            Err(error) => return Err(Self::bind_failure(ipv6, &error)),
        }
        Self::start(expected_state, timeout, listeners)
    }

    /// Bind to an ephemeral IPv4 loopback port for tests.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the address cannot be bound.
    pub fn bind_on(expected_state: &str, timeout: Duration) -> Result<Self, Failure> {
        Self::bind_port(expected_state, timeout, 0)
    }

    fn bind_failure(addr: SocketAddr, error: &io::Error) -> Failure {
        Failure::blocked(
            "callback.bind_failed",
            format!("could not bind callback listener on {addr}: {error}"),
        )
        .expected("the loopback port to be available")
        .actual(error.to_string())
    }

    fn listener_addr(listener: &TcpListener) -> Result<SocketAddr, Failure> {
        listener.local_addr().map_err(|e| {
            Failure::failed(
                "callback.addr_failed",
                format!("could not get listener address: {e}"),
            )
        })
    }

    fn start(
        expected_state: &str,
        timeout: Duration,
        listeners: Vec<TcpListener>,
    ) -> Result<Self, Failure> {
        let socket_addr = Self::listener_addr(listeners.first().ok_or_else(|| {
            Failure::failed("callback.bind_failed", "no loopback listener was bound")
        })?)?;
        let expected = expected_state.to_owned();

        let shutdown = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();

        let mut worker_listeners = Vec::with_capacity(listeners.len());
        for listener in &listeners {
            listener.set_nonblocking(true).map_err(|e| {
                Failure::failed(
                    "callback.nonblocking_failed",
                    format!("could not set non-blocking mode: {e}"),
                )
            })?;
            worker_listeners.push(listener.try_clone().map_err(|e| {
                Failure::failed(
                    "callback.clone_failed",
                    format!("could not clone listener: {e}"),
                )
            })?);
        }

        let worker_shutdown = Arc::clone(&shutdown);
        let worker = thread::spawn(move || {
            Self::worker_loop(worker_listeners, &tx, &worker_shutdown, &expected, timeout);
        });

        Ok(Self {
            listeners,
            shutdown,
            receiver: rx,
            worker: Some(worker),
            addr: socket_addr,
        })
    }

    /// The bound socket address (useful to know which port was assigned).
    #[must_use]
    pub fn addr(&self) -> std::net::SocketAddr {
        self.addr
    }

    /// Block until the callback arrives or the timeout expires.
    ///
    /// Consumes `self` — the server is single-use by design.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] on timeout, invalid request, state mismatch,
    /// missing code, or OAuth error.
    pub fn wait(mut self) -> Result<AuthorizationCode, Failure> {
        let result = match self.receiver.recv() {
            Ok(result) => result,
            Err(_) => Err(Failure::failed(
                "callback.worker_exited",
                "callback worker exited before sending a result",
            )),
        };

        self.release_listener();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }

        result
    }

    fn release_listener(&mut self) {
        for listener in self.listeners.drain(..) {
            // A child forked by any thread inherits this descriptor until it
            // execs, which keeps the socket listening past close. Linux tears a
            // listening socket down on shutdown for every descriptor copy, so the
            // port is free on return; other platforms reject shutdown on a
            // listener, so there the port is only freed once every copy closes.
            #[cfg(target_os = "linux")]
            let _ = TcpStream::from(std::os::fd::OwnedFd::from(listener)).shutdown(Shutdown::Both);
            #[cfg(not(target_os = "linux"))]
            drop(listener);
        }
    }

    // -- worker -----------------------------------------------------------

    fn worker_loop(
        listeners: Vec<TcpListener>,
        tx: &mpsc::Sender<Result<AuthorizationCode, Failure>>,
        shutdown: &Arc<AtomicBool>,
        expected_state: &str,
        timeout: Duration,
    ) {
        let deadline = Instant::now() + timeout;

        loop {
            if Instant::now() >= deadline || shutdown.load(Ordering::Acquire) {
                if tx
                    .send(Err(Failure::failed(
                        "callback.timeout",
                        "timed out waiting for OAuth callback",
                    )))
                    .is_err()
                {
                    #[expect(
                        clippy::print_stderr,
                        reason = "background worker thread with no Report to attach a Warning to; \
                                  the wait() caller already gave up, so this is diagnostic-only"
                    )]
                    {
                        eprintln!(
                            "[ivar] oauth callback: result channel had no receiver; the wait() caller already gave up"
                        );
                    }
                }
                break;
            }

            let accepted = listeners
                .iter()
                .find_map(|listener| match listener.accept() {
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => None,
                    result => Some(result),
                });
            match accepted {
                Some(Ok((stream, _))) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        continue;
                    }
                    match Self::handle_connection(stream, expected_state, deadline) {
                        Handled::Ignored => continue,
                        Handled::Done(result) => {
                            drop(listeners);
                            if tx.send(result).is_err() {
                                #[expect(
                                    clippy::print_stderr,
                                    reason = "background worker thread with no Report to attach a Warning to; \
                                      the wait() caller already gave up, so this is diagnostic-only"
                                )]
                                {
                                    eprintln!(
                                        "[ivar] oauth callback: result channel had no receiver; the wait() caller already gave up"
                                    );
                                }
                            }
                            break;
                        }
                    }
                }
                None => {
                    thread::sleep(Duration::from_millis(10));
                }
                Some(Err(_)) => break,
            }
        }
    }

    fn handle_connection(
        mut stream: TcpStream,
        expected_state: &str,
        deadline: Instant,
    ) -> Handled {
        if let Err(e) = stream.set_nonblocking(false) {
            return Handled::Done(Err(Failure::failed(
                "callback.blocking_failed",
                format!("could not set stream to blocking mode: {e}"),
            )));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Handled::Done(Err(Failure::failed(
                "callback.timeout",
                "timed out waiting for OAuth callback",
            )));
        }
        if let Err(e) = stream.set_write_timeout(Some(READ_TIMEOUT.min(remaining))) {
            return Handled::Done(Err(Failure::failed(
                "callback.read_failed",
                format!("could not set write timeout: {e}"),
            )));
        }

        let request = match Self::read_request_headers(&mut stream, deadline) {
            Ok(request) => request,
            Err(error) => return Handled::Done(Err(error)),
        };
        let (method, path, query) = Self::parse_request_line(&request);

        if method != "GET" {
            Self::respond(
                &mut stream,
                405,
                "Method Not Allowed",
                "<html><body><h1>405</h1><p>Use GET.</p></body></html>",
            );
            return Handled::Done(Err(Failure::failed(
                "callback.method_not_allowed",
                "OAuth callback must be a GET request",
            )
            .expected("GET")
            .actual(method)));
        }

        if path != "/callback" {
            Self::respond(
                &mut stream,
                404,
                "Not Found",
                "<html><body><h1>404</h1><p>Not found.</p></body></html>",
            );
            return Handled::Ignored;
        }

        let params = Self::parse_query(&query);
        match Self::evaluate_callback(&params, expected_state) {
            Ok(code) => {
                Self::respond(
                    &mut stream,
                    200,
                    "OK",
                    "<html><body><h1>Authenticated</h1><p>You may return to the terminal.</p></body></html>",
                );
                Handled::Done(Ok(code))
            }
            Err(boxed) => {
                let (status, reason, body, failure) = *boxed;
                Self::respond(&mut stream, status, reason, body);
                Handled::Done(Err(failure))
            }
        }
    }

    fn read_request_headers(stream: &mut TcpStream, deadline: Instant) -> Result<String, Failure> {
        let mut buf = Vec::new();
        let mut tmp_buf = [0u8; 1024];
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(Failure::failed(
                    "callback.timeout",
                    "timed out waiting for OAuth callback",
                ));
            }
            stream
                .set_read_timeout(Some(READ_TIMEOUT.min(remaining)))
                .map_err(|e| {
                    Failure::failed(
                        "callback.read_failed",
                        format!("could not set read timeout: {e}"),
                    )
                })?;
            let n = stream.read(&mut tmp_buf).map_err(|e| {
                Failure::failed(
                    "callback.read_failed",
                    format!("could not read request: {e}"),
                )
            })?;

            if n == 0 {
                return Err(Failure::failed(
                    "callback.read_failed",
                    "client closed connection before sending complete request headers",
                ));
            }

            buf.extend_from_slice(tmp_buf.get(..n).unwrap_or(&[]));

            if buf.len() > MAX_READ {
                return Err(Failure::failed(
                    "callback.request_too_large",
                    "request headers too large",
                ));
            }

            if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                break;
            }
        }

        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    fn evaluate_callback(
        params: &std::collections::HashMap<String, String>,
        expected_state: &str,
    ) -> Result<AuthorizationCode, Box<(u16, &'static str, &'static str, Failure)>> {
        let state = params.get("state").map(String::as_str).unwrap_or("");
        let code = params.get("code").map(String::as_str);

        if params.contains_key("error") {
            return Err(Box::new((
                400,
                "Bad Request",
                "<html><body><h1>400</h1><p>OAuth error.</p></body></html>",
                Failure::failed("callback.oauth_error", "OAuth authorization error")
                    .expected("code")
                    .actual("error response"),
            )));
        }

        if state != expected_state {
            return Err(Box::new((
                400,
                "Bad Request",
                "<html><body><h1>400</h1><p>Invalid state parameter.</p></body></html>",
                Failure::failed(
                    "callback.state_mismatch",
                    "OAuth state parameter did not match",
                )
                .expected("state to match"),
            )));
        }

        match code {
            Some(c) if !c.is_empty() => Ok(AuthorizationCode(c.to_owned())),
            _ => Err(Box::new((
                400,
                "Bad Request",
                "<html><body><h1>400</h1><p>Missing authorization code.</p></body></html>",
                Failure::failed(
                    "callback.missing_code",
                    "OAuth callback did not contain an authorization code",
                )
                .expected("code parameter")
                .actual("no code in callback"),
            ))),
        }
    }

    pub(crate) fn parse_request_line(request: &str) -> (&str, String, String) {
        let first_line = request.lines().next().unwrap_or("");
        let mut parts = first_line.splitn(3, ' ');
        let method = parts.next().unwrap_or("");
        let full_path = parts.next().unwrap_or("");
        let (path_raw, query_raw) = match full_path.split_once('?') {
            Some((p, q)) => (p, q),
            None => (full_path, ""),
        };
        // Decode the path so %2F becomes /, etc.
        let path = url_decode(path_raw);
        let query = query_raw.to_owned();
        (method, path, query)
    }

    pub(crate) fn parse_query(query: &str) -> std::collections::HashMap<String, String> {
        let mut params = std::collections::HashMap::new();
        if query.is_empty() {
            return params;
        }
        for pair in query.split('&') {
            if let Some((key, value)) = pair.split_once('=') {
                params.insert(url_decode(key), url_decode(value));
            }
        }
        params
    }

    fn respond(stream: &mut TcpStream, status: u16, reason: &str, body: &str) {
        let response = format!(
            "HTTP/1.1 {status} {reason}\r\n\
             Content-Type: text/html; charset=utf-8\r\n\
             Content-Length: {}\r\n\
             Connection: close\r\n\
             \r\n\
             {body}",
            body.len(),
        );
        let _ = stream.write_all(response.as_bytes());
        let _ = stream.flush();
        let _ = stream.shutdown(Shutdown::Write);
    }
}

impl Drop for CallbackServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Release);
        self.release_listener();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/infra/http_callback.rs"]
mod tests;
