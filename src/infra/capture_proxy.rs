//! Loopback HTTP boundary for opt-in model capture. Only an opted-in caller
//! starts it, and each agent request goes to the upstream that caller selected.

mod http;
mod transport;

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

use ureq::http::{HeaderMap, Method, StatusCode};

/// Fixed model API selected by the caller.
#[derive(Clone, Copy, Debug)]
pub enum Upstream {
    Anthropic,
    CodexChatGpt,
    CodexApi,
}

impl Upstream {
    #[must_use]
    pub const fn base(self) -> &'static str {
        match self {
            Self::Anthropic => "https://api.anthropic.com",
            Self::CodexChatGpt => "https://chatgpt.com/backend-api/codex",
            Self::CodexApi => "https://api.openai.com/v1",
        }
    }

    #[must_use]
    pub const fn provider(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::CodexChatGpt | Self::CodexApi => "openai",
        }
    }

    const fn prefix(self) -> &'static str {
        match self {
            Self::Anthropic => "",
            Self::CodexChatGpt => "/backend-api/codex",
            Self::CodexApi => "/v1",
        }
    }

    fn captures(self, method: &Method, path: &str) -> bool {
        method == Method::POST
            && match self {
                Self::Anthropic => path == "/v1/messages",
                Self::CodexChatGpt | Self::CodexApi => path.ends_with("/responses"),
            }
    }
}

/// Exchange delivered to the capture writer after the response finishes.
pub struct Exchange {
    pub upstream: Upstream,
    pub timestamp: SystemTime,
    pub sequence: u64,
    pub method: Method,
    pub path: String,
    pub status: u16,
    /// The entire response was forwarded and retained.
    pub complete: bool,
    pub header_names: Vec<String>,
    /// The upstream's `request-id` response header, when it sent one.
    pub response_request_id: Option<String>,
    pub encoding: Option<String>,
    pub request: Vec<u8>,
    pub response: Vec<u8>,
}

impl std::fmt::Debug for Exchange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Exchange")
            .field("upstream", &self.upstream)
            .field("sequence", &self.sequence)
            .field("status", &self.status)
            .field("complete", &self.complete)
            .finish_non_exhaustive()
    }
}

/// A running loopback listener. Dropping it stops accepting new connections.
#[derive(Debug)]
pub struct Proxy {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    listener: Option<JoinHandle<()>>,
}

impl Proxy {
    /// Start a proxy on a free loopback port with a capture writer.
    ///
    /// Only a request whose path starts with `/<token>` is served: the prefix
    /// is removed before the request is forwarded. Any other request gets an
    /// empty `404`, reaches no upstream and is not written.
    ///
    /// # Errors
    /// Returns an error if binding or starting the listener fails.
    pub fn start(
        upstream: Upstream,
        token: String,
        save: impl Fn(Exchange) -> io::Result<()> + Send + Sync + 'static,
    ) -> io::Result<Self> {
        Self::listen(upstream, upstream.base().to_owned(), token, save)
    }

    #[cfg(test)]
    pub(crate) fn start_test(
        upstream: Upstream,
        addr: SocketAddr,
        save: impl Fn(Exchange) -> io::Result<()> + Send + Sync + 'static,
    ) -> io::Result<Self> {
        assert!(addr.ip().is_loopback());
        Self::listen(
            upstream,
            format!("http://{addr}{}", upstream.prefix()),
            TEST_TOKEN.to_owned(),
            save,
        )
    }

    fn listen(
        upstream: Upstream,
        base: String,
        token: String,
        save: impl Fn(Exchange) -> io::Result<()> + Send + Sync + 'static,
    ) -> io::Result<Self> {
        Bound::bind()?.serve_with(upstream, base, token, save)
    }

    /// Reserve a free loopback port without serving it yet, so the caller
    /// can learn the port, change its own restrictions, and only then start
    /// the threads that serve.
    ///
    /// # Errors
    /// Returns an error if no loopback port can be bound.
    pub fn bind() -> io::Result<Bound> {
        Bound::bind()
    }

    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.addr
    }
}

/// A bound loopback port that nothing serves yet.
#[derive(Debug)]
pub struct Bound {
    listener: TcpListener,
    addr: SocketAddr,
}

impl Bound {
    fn bind() -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let addr = listener.local_addr()?;
        Ok(Self { listener, addr })
    }

    #[must_use]
    pub const fn local_addr(&self) -> SocketAddr {
        self.addr
    }

    /// Serve this port. The serving threads are spawned here, so they carry
    /// whatever restrictions the calling thread has by now.
    ///
    /// # Errors
    /// Returns an error if the listener thread cannot start.
    pub fn serve(
        self,
        upstream: Upstream,
        token: String,
        save: impl Fn(Exchange) -> io::Result<()> + Send + Sync + 'static,
    ) -> io::Result<Proxy> {
        self.serve_with(upstream, upstream.base().to_owned(), token, save)
    }

    fn serve_with(
        self,
        upstream: Upstream,
        base: String,
        token: String,
        save: impl Fn(Exchange) -> io::Result<()> + Send + Sync + 'static,
    ) -> io::Result<Proxy> {
        let Self { listener, addr } = self;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let state = Arc::new(State {
            upstream,
            base,
            token,
            save,
            loop_guard: Mutex::default(),
            write_warned: AtomicBool::default(),
            sequence: AtomicU64::default(),
        });
        let listener = thread::Builder::new()
            .name("capture-listener".into())
            .spawn(move || {
                for client in listener.incoming() {
                    if stopped.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(client) = client else { break };
                    let state = Arc::clone(&state);
                    let _ = thread::Builder::new()
                        .name("capture-client".into())
                        .spawn(move || {
                            let _ = state.handle(client);
                        });
                }
            })?;
        Ok(Proxy {
            addr,
            stop,
            listener: Some(listener),
        })
    }
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.addr);
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }
    }
}

struct State<F> {
    upstream: Upstream,
    base: String,
    /// The per-launch secret every request path starts with. Memory only.
    token: String,
    save: F,
    loop_guard: Mutex<LoopGuard>,
    write_warned: AtomicBool,
    sequence: AtomicU64,
}

impl<F: Fn(Exchange) -> io::Result<()>> State<F> {
    fn handle(&self, mut client: TcpStream) -> io::Result<()> {
        client.set_nodelay(true)?;
        client.set_read_timeout(Some(Duration::from_secs(30)))?;
        client.set_write_timeout(Some(Duration::from_secs(30)))?;
        let request = match http::read_request(&mut client) {
            Ok(request) => request,
            Err(status) => return http::reply(&mut client, status),
        };
        let method = request.method().clone();
        let Some(target) = strip_token(&self.token, request.uri()) else {
            return http::reply_not_found(&mut client);
        };
        let path = target
            .split_once('?')
            .map_or(target.as_str(), |(path, _)| path);
        let url = upstream_url(&self.base, self.upstream.prefix(), path, &target);
        let timestamp = SystemTime::now();
        let response = transport::forward(&client, &request, &url);
        let Ok(mut response) = response else {
            return http::reply(&mut client, StatusCode::BAD_GATEWAY);
        };
        let status = response.status();
        let capture = self.upstream.captures(&method, path)
            && self
                .loop_guard
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .record(Instant::now(), &method, path, status);
        let response_request_id = response
            .headers()
            .get("request-id")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let mut bytes = Vec::new();
        let result = http::write_response(
            &mut client,
            &method,
            &mut response,
            capture.then_some(&mut bytes),
        );
        drop(response);
        if capture {
            let exchange = Exchange {
                upstream: self.upstream,
                timestamp,
                sequence: self.sequence.fetch_add(1, Ordering::Relaxed),
                method,
                path: redact_target(&target),
                status: status.as_u16(),
                complete: matches!(result, Ok(true)),
                header_names: safe_header_names(request.headers()),
                response_request_id,
                encoding: request_encoding(request.headers()),
                request: request.into_body(),
                response: bytes,
            };
            if (self.save)(exchange).is_err() && !self.write_warned.swap(true, Ordering::Relaxed) {
                anstream::eprintln!("warning: could not write model request capture");
            }
        }
        result.map(|_| ())
    }
}

/// The request target with the `/<token>` prefix removed, or `None` when the
/// path does not start with it.
fn strip_token(token: &str, uri: &ureq::http::Uri) -> Option<String> {
    let path = uri.path().strip_prefix('/')?;
    let (given, rest) = path.split_at_checked(token.len())?;
    if !constant_time_eq(given.as_bytes(), token.as_bytes()) {
        return None;
    }
    let path = match rest {
        "" => "/",
        rest if rest.starts_with('/') => rest,
        _ => return None,
    };
    Some(match uri.query() {
        Some(query) => format!("{path}?{query}"),
        None => path.to_owned(),
    })
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn upstream_url(base: &str, prefix: &str, path: &str, target: &str) -> String {
    if !prefix.is_empty()
        && path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    {
        let origin = base.strip_suffix(prefix).unwrap_or(base);
        format!("{origin}{target}")
    } else {
        format!("{base}{target}")
    }
}

fn request_encoding(headers: &HeaderMap) -> Option<String> {
    let encodings = headers.get_all("content-encoding");
    let mut values = encodings.iter();
    let mut combined = String::from_utf8_lossy(values.next()?.as_bytes()).into_owned();
    for value in values {
        combined.push_str(", ");
        combined.push_str(&String::from_utf8_lossy(value.as_bytes()));
    }
    Some(combined)
}

fn safe_header_names(headers: &HeaderMap) -> Vec<String> {
    let mut names: Vec<_> = headers
        .keys()
        .map(ureq::http::HeaderName::as_str)
        .filter(|name| {
            !matches!(
                *name,
                "authorization"
                    | "proxy-authorization"
                    | "cookie"
                    | "set-cookie"
                    | "chatgpt-account-id"
            ) && !["token", "secret", "key"]
                .iter()
                .any(|part| name.contains(part))
        })
        .map(str::to_owned)
        .collect();
    names.sort_unstable();
    names
}

fn redact_target(target: &str) -> String {
    let Some((path, query)) = target.split_once('?') else {
        return target.to_owned();
    };
    let query = query
        .split('&')
        .map(|part| {
            let (name, _) = part.split_once('=').unwrap_or((part, ""));
            if sensitive_query_name(name) {
                format!("{name}=REDACTED")
            } else {
                part.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("&");
    format!("{path}?{query}")
}

fn sensitive_query_name(name: &str) -> bool {
    let mut decoded = Vec::new();
    let mut bytes = name.bytes();
    while let Some(byte) = bytes.next() {
        let byte = if byte == b'%' {
            let Some(high) = bytes
                .next()
                .and_then(|digit| char::from(digit).to_digit(16))
            else {
                return false;
            };
            let Some(low) = bytes
                .next()
                .and_then(|digit| char::from(digit).to_digit(16))
            else {
                return false;
            };
            u8::try_from(high * 16 + low).unwrap_or_default()
        } else {
            byte
        };
        decoded.push(byte.to_ascii_lowercase());
    }
    matches!(
        decoded.as_slice(),
        b"key" | b"api_key" | b"token" | b"access_token"
    )
}

#[derive(Default)]
struct LoopGuard {
    recent: HashMap<(Method, String, StatusCode), Episode>,
}

#[derive(Default)]
struct Episode {
    arrivals: VecDeque<Instant>,
    warned: bool,
}

impl LoopGuard {
    fn record(&mut self, now: Instant, method: &Method, path: &str, status: StatusCode) -> bool {
        let window = Duration::from_secs(2);
        self.recent.retain(|_, episode| {
            while episode
                .arrivals
                .front()
                .is_some_and(|time| now.duration_since(*time) >= window)
            {
                episode.arrivals.pop_front();
            }
            !episode.arrivals.is_empty()
        });
        let episode = self
            .recent
            .entry((method.clone(), path.to_owned(), status))
            .or_default();
        episode.arrivals.push_back(now);
        if episode.arrivals.len() <= 20 {
            return true;
        }
        episode.arrivals.pop_front();
        if !episode.warned {
            anstream::eprintln!(
                "warning: model request capture suppressed for a repeating request"
            );
            episode.warned = true;
        }
        false
    }
}

#[cfg(test)]
pub(crate) const TEST_TOKEN: &str = "test-token";

#[cfg(test)]
#[path = "../../tests/unit/infra/capture_proxy.rs"]
mod tests;
