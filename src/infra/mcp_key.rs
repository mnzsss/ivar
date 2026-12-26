//! The one request that checks a fixed key, for
//! `ivar mcp auth <server> --token-stdin`.
//!
//! This module reaches into `ureq` — the network boundary. It sends the key
//! only to the URL of the server the person asked to store it for.

use std::time::Duration;

use super::mcp_oauth::{Deadline, initialize_request};

/// How long the check may take.
pub const KEY_CHECK_BUDGET: Duration = Duration::from_secs(30);

/// What a server answered to an `initialize` carrying the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyCheck {
    /// A 2xx.
    Accepted,
    /// A 401 or a 403.
    Refused(u16),
    /// Any other answer, or none: why the key could not be judged.
    Unchecked(String),
}

/// POST one `initialize` to `server_url` with `key` as its bearer token,
/// following no redirect. Nothing returned carries the key.
#[must_use]
pub fn check(server_url: &str, key: &str, deadline: &Deadline) -> KeyCheck {
    let target = server_url.to_owned();
    let authorization = format!("Bearer {key}");
    let body = initialize_request();
    let answer = deadline.send(move |left| {
        let response = ureq::post(&target)
            .config()
            .http_status_as_error(false)
            .timeout_global(Some(left))
            // A redirect would take the key away from the declared URL.
            .max_redirects(0)
            .build()
            .header("Authorization", &authorization)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json, text/event-stream")
            .send(body)?;
        // The body is not read: an event stream may stay open.
        Ok(response.status())
    });
    match answer {
        Ok(status) if status.is_success() => KeyCheck::Accepted,
        Ok(status) if matches!(status.as_u16(), 401 | 403) => KeyCheck::Refused(status.as_u16()),
        Ok(status) => KeyCheck::Unchecked(format!("the server answered HTTP {status}")),
        Err(why) => KeyCheck::Unchecked(why),
    }
}

#[cfg(test)]
#[path = "../../tests/unit/infra/mcp_key.rs"]
mod tests;
