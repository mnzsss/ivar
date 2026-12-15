//! Temporary loopback HTTP listener for the OAuth callback (`R-CALLBACK`).
//!
//! Figma's authorization-code flow redirects the browser to a local URL
//! carrying the `code` and `state` query parameters. This module owns that
//! transient listener. It binds `127.0.0.1:19876` by default, accepts exactly one
//! `GET /callback`, validates `state`, and yields the authorization code.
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

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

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
    /// Bind to `127.0.0.1:19876` — the production callback address.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the port is already in use.
    pub fn bind(expected_state: &str, timeout: Duration) -> Result<Self, Failure> {
        Self::bind_port(expected_state, timeout, OAUTH_CALLBACK_PORT)
    }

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

    /// The full authorization callback URL to print for the user.
    #[must_use]
    pub fn authorization_callback_url(&self) -> String {
        let addr = self.addr();
        format!("http://{addr}/callback")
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
                    let result = Self::handle_connection(stream, expected_state);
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
    ) -> Result<AuthorizationCode, Failure> {
        stream.set_nonblocking(false).map_err(|e| {
            Failure::failed(
                "callback.blocking_failed",
                format!("could not set stream to blocking mode: {e}"),
            )
        })?;
        stream.set_read_timeout(Some(READ_TIMEOUT)).map_err(|e| {
            Failure::failed(
                "callback.read_failed",
                format!("could not set read timeout: {e}"),
            )
        })?;
        stream.set_write_timeout(Some(READ_TIMEOUT)).map_err(|e| {
            Failure::failed(
                "callback.read_failed",
                format!("could not set write timeout: {e}"),
            )
        })?;

        let request = Self::read_request_headers(&mut stream)?;
        let (method, path, query) = Self::parse_request_line(&request);

        if method != "GET" {
            Self::respond(
                &mut stream,
                405,
                "Method Not Allowed",
                "<html><body><h1>405</h1><p>Use GET.</p></body></html>",
            );
            return Err(Failure::failed(
                "callback.method_not_allowed",
                "OAuth callback must be a GET request",
            )
            .expected("GET")
            .actual(method));
        }

        if path != "/callback" {
            Self::respond(
                &mut stream,
                400,
                "Bad Request",
                "<html><body><h1>400</h1><p>Invalid callback path.</p></body></html>",
            );
            return Err(Failure::failed(
                "callback.invalid_request",
                "OAuth callback received on unexpected path",
            )
            .expected("/callback")
            .actual(path));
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
                Ok(code)
            }
            Err(boxed) => {
                let (status, reason, body, failure) = *boxed;
                Self::respond(&mut stream, status, reason, body);
                Err(failure)
            }
        }
    }

    fn read_request_headers(stream: &mut TcpStream) -> Result<String, Failure> {
        let mut buf = Vec::new();
        let mut tmp_buf = [0u8; 1024];
        loop {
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

fn loopback_unavailable(error: &io::Error) -> bool {
    if matches!(
        error.kind(),
        io::ErrorKind::AddrNotAvailable | io::ErrorKind::Unsupported
    ) {
        return true;
    }
    #[cfg(unix)]
    let address_family_unsupported = rustix::io::Errno::AFNOSUPPORT.raw_os_error();
    #[cfg(windows)]
    let address_family_unsupported = 10047; // WSAEAFNOSUPPORT

    #[cfg(any(unix, windows))]
    {
        error.raw_os_error() == Some(address_family_unsupported)
    }
    #[cfg(not(any(unix, windows)))]
    false
}

/// Percent-decode a query-string component: `%XX` → byte, `+` → space.
fn url_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes.get(i) {
            Some(b'+') => {
                out.push(b' ');
                i += 1;
            }
            Some(b'%') if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (
                    hex_val(*bytes.get(i + 1).unwrap_or(&0)),
                    hex_val(*bytes.get(i + 2).unwrap_or(&0)),
                ) {
                    out.push(hi * 16 + lo);
                    i += 3;
                } else if let Some(b) = bytes.get(i) {
                    out.push(*b);
                    i += 1;
                }
            }
            Some(b) => {
                out.push(*b);
                i += 1;
            }
            None => break,
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
#[path = "../../tests/unit/infra/http_callback.rs"]
mod tests;
