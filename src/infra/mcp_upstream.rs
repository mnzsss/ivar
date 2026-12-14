//! One Streamable HTTP POST to a proxied MCP server: the network call behind
//! `ivar mcp proxy`, which the user asked for by declaring the server and
//! logging in to it.

use std::time::Duration;

use crate::error::Failure;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);

/// The server side of the proxy.
pub trait McpUpstream {
    /// POST `body` with `headers`. An HTTP error status is a response, not an error.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] when no response arrives.
    fn post(&self, headers: &[(String, String)], body: &str) -> Result<UpstreamResponse, Failure>;
}

pub struct UpstreamResponse {
    pub status: u16,
    pub session_id: Option<String>,
    pub content_type: Option<String>,
    pub body: Box<dyn std::io::Read + Send>,
}

impl std::fmt::Debug for UpstreamResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpstreamResponse")
            .field("status", &self.status)
            .field("content_type", &self.content_type)
            .finish_non_exhaustive()
    }
}

#[derive(Debug)]
pub struct HttpUpstream {
    agent: ureq::Agent,
    url: String,
}

impl HttpUpstream {
    #[must_use]
    pub fn new(url: &str) -> Self {
        // No overall timeout: a tool call may stream for minutes.
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            // A redirect would leave the URL the manifest declares.
            .max_redirects(0)
            // A compressed stream arrives by compressor block, not by event.
            .accept_encoding("identity")
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .build()
            .into();
        Self {
            agent,
            url: url.to_owned(),
        }
    }
}

impl McpUpstream for HttpUpstream {
    fn post(&self, headers: &[(String, String)], body: &str) -> Result<UpstreamResponse, Failure> {
        let mut request = self.agent.post(self.url.as_str());
        for (name, value) in headers {
            request = request.header(name.as_str(), value.as_str());
        }
        let response = request.send(body).map_err(|error| {
            Failure::failed(
                "mcp_proxy.request_failed",
                format!("the request to the MCP server failed: {error}"),
            )
        })?;
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .map(str::to_owned)
        };
        let status = response.status().as_u16();
        let session_id = header("mcp-session-id");
        let content_type = header("content-type");
        Ok(UpstreamResponse {
            status,
            session_id,
            content_type,
            body: Box::new(response.into_body().into_reader()),
        })
    }
}
