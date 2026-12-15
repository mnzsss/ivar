//! The fake authorization server and the `FlowOps` that drives it.

use super::*;

/// What the fake authorization server offers, and what was asked of it.
pub(super) struct Fake {
    pub(super) cimd: bool,
    pub(super) refresh_token: Option<&'static str>,
    pub(super) discovery_fails: bool,
    pub(super) callback_fails: bool,
    pub(super) discoveries: Cell<usize>,
    pub(super) browsers: Cell<usize>,
    pub(super) auth_url: RefCell<String>,
    pub(super) redirect_uri: RefCell<String>,
    pub(super) callback_port: Cell<u16>,
}

pub(super) fn fake(cimd: bool, refresh_token: Option<&'static str>) -> Fake {
    Fake {
        cimd,
        refresh_token,
        discovery_fails: false,
        callback_fails: false,
        discoveries: Cell::new(0),
        browsers: Cell::new(0),
        auth_url: RefCell::new(String::new()),
        redirect_uri: RefCell::new(String::new()),
        callback_port: Cell::new(0),
    }
}

/// The real pre-registration and the real hall store; only the network and the
/// browser are faked.
pub(super) struct HallOps<'a> {
    pub(super) layout: &'a Layout,
    pub(super) manifest: &'a Manifest,
    pub(super) provider: Provider,
    pub(super) fake: &'a Fake,
}

impl FlowOps for HallOps<'_> {
    fn provider(&self) -> Provider {
        self.provider
    }
    fn preregister(
        &self,
        server: &McpServerDef,
        name: &str,
        endpoints: &OAuthEndpoints,
    ) -> Result<Preregistered, FlowFailure> {
        preregister_if_needed(
            self.layout,
            self.manifest,
            self.provider,
            server,
            name,
            Some(endpoints),
        )
    }
    fn register_local(
        &self,
        server: &McpServerDef,
        endpoints: &OAuthEndpoints,
    ) -> Result<Preregistered, FlowFailure> {
        crate::action::mcp::auth::preregister::register_local(self.layout, server, Some(endpoints))
    }
    fn discover(&self, url: &str) -> Result<DiscoveryOutcome, Failure> {
        self.fake.discoveries.set(self.fake.discoveries.get() + 1);
        if self.fake.discovery_fails {
            return Err(Failure::failed(
                "mcp_oauth.discover_unexpected_status",
                "MCP server returned 503 instead of 401",
            ));
        }
        Ok(DiscoveryOutcome::Endpoints(OAuthEndpoints {
            authorization_endpoint: format!("{url}/authorize"),
            token_endpoint: format!("{url}/token"),
            resource: Some(url.to_owned()),
            scopes_supported: None,
            challenge_scope: None,
            resource_scopes: None,
            registration_endpoint: None,
            client_id_metadata_document_supported: self.fake.cimd,
        }))
    }
    fn discover_unchallenged(&self, _: &str) -> Result<OAuthEndpoints, Failure> {
        unreachable!("the fake always challenges")
    }
    fn bind(&self, state: &str, redirect_uri: &str, port: u16) -> Result<CallbackServer, Failure> {
        self.fake.callback_port.set(port);
        flow::bind_callback(state, redirect_uri, 0, Duration::from_secs(2))
    }
    fn output_url(&self, url: &str) {
        self.fake.browsers.set(self.fake.browsers.get() + 1);
        url.clone_into(&mut self.fake.auth_url.borrow_mut());
    }
    fn wait_code(&self, listener: CallbackServer) -> Result<AuthorizationCode, Failure> {
        if self.fake.callback_fails {
            return Err(Failure::failed("callback.timeout", "no callback arrived"));
        }
        let url = self.fake.auth_url.borrow();
        let state = url
            .split('&')
            .find_map(|param| param.strip_prefix("state="))
            .unwrap();
        let mut addr = listener.addr();
        if url.contains("redirect_uri=http%3A%2F%2Flocalhost%3A")
            && TcpListener::bind((Ipv6Addr::LOCALHOST, 0)).is_ok()
        {
            addr.set_ip(Ipv6Addr::LOCALHOST.into());
        }
        let mut browser = TcpStream::connect(addr).unwrap();
        write!(
            browser,
            "GET /callback?code=code&state={state} HTTP/1.1\r\nHost: {}\r\n\r\n",
            addr
        )
        .unwrap();
        listener.wait()
    }
    fn exchange(
        &self,
        _: &str,
        _: &str,
        redirect_uri: &str,
        _: &str,
        _: &str,
        _: Option<&str>,
        _: AuthMode,
        _: Option<&str>,
    ) -> Result<Tokens, Failure> {
        redirect_uri.clone_into(&mut self.fake.redirect_uri.borrow_mut());
        Ok(Tokens {
            access_token: "at".to_owned(),
            refresh_token: self.fake.refresh_token.map(str::to_owned),
            expires_at: None,
            scope: None,
        })
    }
    fn write(&self, server: &str, token: &mcp_tokens::McpToken) -> Result<(), Failure> {
        mcp_tokens::write(self.layout, server, token)
    }
    fn verify(&self, server: &str) -> Result<bool, Failure> {
        Ok(mcp_tokens::read(self.layout, server)?.is_some())
    }
}
