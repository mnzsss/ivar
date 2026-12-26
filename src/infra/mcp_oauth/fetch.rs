//! The metadata requests of `ivar mcp auth`, and the time limit every request
//! of that login keeps.
//!
//! This module reaches into `ureq` — the network boundary. It asks only for
//! the OAuth metadata of the server the person ran `ivar mcp auth` for.

use std::io::Read as _;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use super::endpoint;
use crate::error::Failure;

/// How long discovery, all of its requests together, may take.
pub const DISCOVERY_BUDGET: Duration = Duration::from_secs(30);

/// How long [`Deadline::send`] waits past the deadline for `ureq` to report
/// its own timeout.
const GRACE: Duration = Duration::from_millis(500);

/// The time by which a group of requests must have been answered.
#[derive(Debug, Clone, Copy)]
pub struct Deadline {
    at: Instant,
    budget: Duration,
}

impl Deadline {
    #[must_use]
    pub fn after(budget: Duration) -> Self {
        Self {
            at: Instant::now() + budget,
            budget,
        }
    }

    pub(crate) fn remaining(&self) -> Duration {
        self.at.saturating_duration_since(Instant::now())
    }

    /// Why a request under this deadline got no response.
    pub(crate) fn explain(&self, error: &ureq::Error) -> String {
        if matches!(error, ureq::Error::Timeout(_)) || self.remaining().is_zero() {
            self.expired()
        } else {
            error.to_string()
        }
    }

    fn expired(&self) -> String {
        format!("no answer within {:?}", self.budget)
    }

    /// Run `request`, giving it the time left, and give up when that is over.
    /// None starts after the deadline.
    ///
    /// `ureq`'s own timeout allows another second for each read once the time
    /// is over, so a server sending a byte at a time would never be left:
    /// the request runs on a thread that is waited on no longer than this.
    pub(crate) fn send<T: Send + 'static>(
        &self,
        request: impl FnOnce(Duration) -> Result<T, ureq::Error> + Send + 'static,
    ) -> Result<T, String> {
        let left = self.remaining();
        if left.is_zero() {
            return Err(self.expired());
        }
        let (answer, answered) = mpsc::channel();
        std::thread::spawn(move || {
            // Nobody listens once the wait is over.
            let _ = answer.send(request(left));
        });
        match answered.recv_timeout(left + GRACE) {
            Ok(result) => result.map_err(|error| self.explain(&error)),
            Err(_) => Err(self.expired()),
        }
    }
}

/// The status and the whole body of `response`.
pub(crate) fn read_response(
    response: ureq::http::Response<ureq::Body>,
) -> Result<(ureq::http::StatusCode, String), ureq::Error> {
    let status = response.status();
    let mut body = String::new();
    response.into_body().as_reader().read_to_string(&mut body)?;
    Ok((status, body))
}

/// GET `url`: the body of a 200, `None` for a URL that holds no document. A
/// 429 or a 5xx does not say whether one is there, so it fails. A server
/// declared with `https` is never followed to `http`, on any redirect.
pub(super) fn get_ok(
    server_url: &str,
    url: &str,
    deadline: &Deadline,
) -> Result<Option<String>, Failure> {
    let https_only = endpoint::https_only(server_url);
    let target = url.to_owned();
    let (status, body) = deadline
        .send(move |left| {
            let response = ureq::get(&target)
                .config()
                .http_status_as_error(false)
                .https_only(https_only)
                .timeout_global(Some(left))
                .build()
                .call()?;
            // Only a 200 is read: any other body is no document.
            if response.status().as_u16() == 200 {
                read_response(response)
            } else {
                Ok((response.status(), String::new()))
            }
        })
        .map_err(|why| {
            Failure::failed(
                "mcp_oauth.discover_metadata",
                format!("could not fetch OAuth metadata: {why}"),
            )
            .expected("the metadata endpoint to respond")
        })?;
    if status.as_u16() == 429 || status.is_server_error() {
        return Err(Failure::failed(
            "mcp_oauth.discover_metadata",
            format!("could not read OAuth metadata: HTTP {status}"),
        )
        .expected("the metadata, or a 404")
        .actual(format!("HTTP {status} from {url}")));
    }
    Ok((status.as_u16() == 200).then_some(body))
}

/// The first of `urls` that answers 200 with a body `parse` accepts. When
/// none does, a URL that could not be read says why, else the first rejected
/// body; `None` if no URL holds a document.
pub(super) fn first_metadata<T>(
    urls: &[String],
    fetch: &dyn Fn(&str) -> Result<Option<String>, Failure>,
    parse: impl Fn(&str) -> Result<T, Failure>,
) -> Result<Option<T>, Failure> {
    let (mut unread, mut rejected) = (None, None);
    for url in urls {
        match fetch(url) {
            Ok(Some(body)) => match parse(&body) {
                Ok(metadata) => return Ok(Some(metadata)),
                Err(failure) => rejected = rejected.or(Some(failure)),
            },
            Ok(None) => {}
            Err(failure) => unread = unread.or(Some(failure)),
        }
    }
    unread.or(rejected).map_or(Ok(None), Err)
}

#[cfg(test)]
#[path = "../../../tests/unit/infra/mcp_oauth/fetch.rs"]
mod tests;
