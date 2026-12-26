//! The fake `FlowOps` the pipeline tests drive.

use super::*;

pub(super) struct MockOps {
    pub(super) events: RefCell<Vec<PipelineEvent>>,
    pub(super) fail_at: Option<PipelineEvent>,
    /// The server name and token step 8 stored.
    pub(super) written: RefCell<Option<(String, McpToken)>>,
    /// What step 2 hands back. Defaults to a client already registered with a
    /// secret; the regression test below swaps in what Figma returns.
    pub(super) prereg: Option<Preregistered>,
    /// When set, `discover` reports this token endpoint and `exchange` performs
    /// the real [`oauth::exchange_code`] against it instead of faking success.
    pub(super) token_endpoint: Option<String>,
    /// `discover` asks the server at the URL, for a loopback one.
    pub(super) real_discovery: bool,
    pub(super) provider: Provider,
    pub(super) label: Option<String>,
    /// How many exchanges are still to be refused with `invalid_client`.
    pub(super) invalid_client: std::cell::Cell<u8>,
}

impl Default for MockOps {
    fn default() -> Self {
        Self {
            events: RefCell::new(Vec::new()),
            fail_at: None,
            written: RefCell::new(None),
            prereg: None,
            token_endpoint: None,
            real_discovery: false,
            provider: Provider::OpenCode,
            label: None,
            invalid_client: std::cell::Cell::new(0),
        }
    }
}

impl FlowOps for MockOps {
    fn account_label(&self) -> Option<&str> {
        self.label.as_deref()
    }
    fn provider(&self) -> Provider {
        self.provider
    }
    fn preregister(
        &self,
        _: &McpServerDef,
        _: &OAuthEndpoints,
    ) -> Result<Preregistered, flow::FlowFailure> {
        self.events.borrow_mut().push(PipelineEvent::Preregister);
        if self.fail_at == Some(PipelineEvent::Preregister) {
            return Err(flow::FlowFailure::refusal(Failure::failed("fail", "fail")));
        }
        Ok(match &self.prereg {
            Some(prereg) => Preregistered {
                report: prereg.report.clone(),
                client_id: prereg.client_id.clone(),
                secret: prereg.secret.clone(),
                auth_mode: prereg.auth_mode,
            },
            None => Preregistered {
                report: Preregistration::NotNeeded,
                client_id: Some("id".to_owned()),
                secret: Some("secret".to_owned()),
                auth_mode: AuthMode::ClientSecretPost,
            },
        })
    }
    fn register_local(
        &self,
        _: &McpServerDef,
        _: &OAuthEndpoints,
    ) -> Result<Preregistered, flow::FlowFailure> {
        self.events.borrow_mut().push(PipelineEvent::RegisterLocal);
        if self.fail_at == Some(PipelineEvent::RegisterLocal) {
            return Err(flow::FlowFailure::refusal(
                Failure::blocked(
                    "mcp.no_registration_endpoint",
                    "`figma`'s authorization server offers no client registration",
                )
                .actual("no `registration_endpoint`"),
            ));
        }
        Ok(Preregistered {
            report: Preregistration::RegisteredLocally,
            client_id: Some("fresh".to_owned()),
            secret: Some("fresh-secret".to_owned()),
            auth_mode: AuthMode::ClientSecretPost,
        })
    }
    fn discover(&self, url: &str) -> Result<DiscoveryOutcome, Failure> {
        self.events.borrow_mut().push(PipelineEvent::Discover);
        if self.real_discovery {
            return mcp_oauth::discover_oauth_endpoints(
                url,
                &Deadline::after(mcp_oauth::DISCOVERY_BUDGET),
            );
        }
        if self.fail_at == Some(PipelineEvent::Discover) {
            return Err(Failure::failed("fail", "fail"));
        }
        Ok(DiscoveryOutcome::Endpoints(OAuthEndpoints {
            authorization_endpoint: "a".to_owned(),
            token_endpoint: self
                .token_endpoint
                .clone()
                .unwrap_or_else(|| "t".to_owned()),
            resource: None,
            scopes_supported: None,
            challenge_scope: None,
            resource_scopes: None,
            registration_endpoint: None,
            client_id_metadata_document_supported: false,
        }))
    }
    fn discover_unchallenged(&self, url: &str) -> Result<OAuthEndpoints, Failure> {
        mcp_oauth::discover_unchallenged_endpoints(
            url,
            &Deadline::after(mcp_oauth::DISCOVERY_BUDGET),
        )
    }
    fn bind(&self, _: &str, _: &str, _: u16) -> Result<CallbackServer, Failure> {
        self.events.borrow_mut().push(PipelineEvent::Bind);
        if self.fail_at == Some(PipelineEvent::Bind) {
            return Err(Failure::failed("fail", "fail"));
        }
        CallbackServer::bind_on("state", Duration::from_secs(1))
    }
    fn output_url(&self, _: &str) {
        self.events.borrow_mut().push(PipelineEvent::OutputUrl);
    }
    fn wait_code(&self, _: CallbackServer) -> Result<AuthorizationCode, Failure> {
        self.events.borrow_mut().push(PipelineEvent::Wait);
        if self.fail_at == Some(PipelineEvent::Wait) {
            return Err(Failure::failed("fail", "fail"));
        }
        Ok(AuthorizationCode("code".to_owned()))
    }
    fn exchange(
        &self,
        endpoint: &str,
        code: &str,
        redirect_uri: &str,
        verifier: &str,
        id: &str,
        secret: Option<&str>,
        mode: AuthMode,
        resource: Option<&str>,
    ) -> Result<Tokens, Failure> {
        self.events.borrow_mut().push(PipelineEvent::Exchange);
        if self.invalid_client.get() > 0 {
            self.invalid_client.set(self.invalid_client.get() - 1);
            return Err(Failure::failed(
                "oauth.exchange_code_refused",
                "token endpoint returned 401 Unauthorized: invalid_client",
            ));
        }
        if self.fail_at == Some(PipelineEvent::Exchange) {
            return Err(Failure::failed("fail", "fail"));
        }
        if self.token_endpoint.is_some() {
            return oauth::exchange_code(
                endpoint,
                code,
                redirect_uri,
                &oauth::CodeVerifier(verifier.to_owned()),
                id,
                secret,
                mode,
                resource,
            );
        }
        Ok(Tokens {
            access_token: "at".to_owned(),
            refresh_token: None,
            expires_at: None,
            scope: None,
        })
    }
    fn write(&self, server: &str, token: &McpToken) -> Result<(), Failure> {
        self.events.borrow_mut().push(PipelineEvent::Write);
        *self.written.borrow_mut() = Some((server.to_owned(), token.clone()));
        if self.fail_at == Some(PipelineEvent::Write) {
            return Err(Failure::failed("fail", "fail"));
        }
        Ok(())
    }
    fn verify(&self, _: &str) -> Result<bool, Failure> {
        self.events.borrow_mut().push(PipelineEvent::Verify);
        if self.fail_at == Some(PipelineEvent::Verify) {
            return Err(Failure::failed("fail", "fail"));
        }
        Ok(true)
    }
}
