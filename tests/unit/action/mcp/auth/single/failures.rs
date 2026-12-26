//! A login that fails, and the one that follows a token nothing can renew.

use super::*;

#[test]
fn a_callback_timeout_is_a_failure_and_stores_no_token() {
    let (_guard, root) = hall(&THREE, &linear());
    let layout = Layout::at(root.clone());
    let server = Fake {
        callback_fails: true,
        ..fake(true, Some("rt"))
    };

    let failure = auth_in(
        &root,
        &input("linear", None, false, false),
        &server,
        prior_states,
    )
    .unwrap_err();

    assert_eq!(failure.code, "callback.timeout");
    assert_eq!(server.browsers.get(), 1);
    assert!(mcp_tokens::read(&layout, "linear").unwrap().is_none());
    // Accepted: pre-registration saved the block before the login finished.
    assert_eq!(oauth_client(&root).as_deref(), Some(CIMD_CLIENT_ID));

    assert_every_config_is_current(&layout);
}

/// Each listed provider's config is what the renderer makes of `ivar.json` as
/// it is now. Compared with the renderer itself: the entry's shape belongs to
/// task 5.
fn assert_every_config_is_current(layout: &Layout) {
    let manifest = Manifest::read(layout).unwrap().unwrap();
    let (_scratch, scratch) = utf8_temp_dir();
    for provider in [Provider::ClaudeCode, Provider::OpenCode, Provider::Omp] {
        let expected = scratch.join(provider.mcp_config_path());
        crate::harness::config::materialise_mcp(
            &expected,
            provider,
            manifest.mcp_servers(),
            manifest.name(),
        )
        .unwrap();
        assert_eq!(
            crate::infra::fs::read_text(&layout.mcp_config(&provider)).unwrap(),
            crate::infra::fs::read_text(&expected).unwrap(),
            "{provider}"
        );
    }
}

#[test]
fn saving_the_client_renders_every_listed_provider() {
    // Ctrl+C at the browser ends the process: this is all that gets written.
    let (_guard, root) = hall(&THREE, &linear());
    let layout = Layout::at(root);
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let server = fake(true, Some("rt"));
    let ops = HallOps {
        layout: &layout,
        manifest: &manifest,
        provider: Provider::ClaudeCode,
        fake: &server,
    };
    let Ok(DiscoveryOutcome::Endpoints(endpoints)) = ops.discover("https://mcp.linear.app/mcp")
    else {
        panic!("the fake offers endpoints");
    };

    ops.preregister(&linear(), &endpoints).unwrap();

    assert_every_config_is_current(&layout);
}

#[test]
fn all_providers_reports_a_failed_login_as_one_failed_run_each() {
    let (_guard, root) = hall(&THREE, &linear());
    let server = Fake {
        callback_fails: true,
        ..fake(true, Some("rt"))
    };

    let report = auth_in(
        &root,
        &input("linear", None, true, false),
        &server,
        prior_states,
    )
    .unwrap();

    assert_eq!(
        providers_of(&report),
        [Provider::ClaudeCode, Provider::OpenCode, Provider::Omp]
    );
    for run in &report.value.runs {
        assert!(!run.authenticated);
        assert_eq!(run.auth_method, AuthMethod::InternalOAuthFlow);
        assert_eq!(run.error.as_deref(), Some("no callback arrived"));
    }
    assert_eq!(
        codes(&report),
        [
            "mcp.provider_auth_failed",
            "mcp.provider_auth_failed",
            "mcp.provider_auth_failed",
            "mcp.one_login"
        ]
    );
    assert!(!report.is_clean());
    assert_every_config_is_current(&Layout::at(root));
}

#[test]
fn a_failed_forced_login_says_nothing_about_the_stored_token() {
    let (_guard, root) = hall(&["claude-code"], &linear());
    auth_in(
        &root,
        &input("linear", None, false, false),
        &fake(true, None),
        prior_states,
    )
    .unwrap();
    let server = Fake {
        callback_fails: true,
        ..fake(true, None)
    };

    let report = auth_in(
        &root,
        &input("linear", None, true, true),
        &server,
        prior_states,
    )
    .unwrap();

    assert_eq!(
        codes(&report),
        ["mcp.provider_auth_failed", "mcp.one_login"]
    );
}

#[test]
fn a_token_the_server_refused_logs_in_again_without_force() {
    let (_guard, root) = hall(&["claude-code"], &linear());
    let layout = Layout::at(root.clone());
    let server = fake(true, Some("rt"));
    let plain = input("linear", None, false, false);
    auth_in(&root, &plain, &server, prior_states).unwrap();
    // What `usable_access_token` stores when nothing can renew the token.
    let mut refused = mcp_tokens::read(&layout, "linear").unwrap().unwrap();
    refused.refresh_token = None;
    refused.expires_at = Some(0.0);
    mcp_tokens::write(&layout, "linear", &refused).unwrap();

    let report = auth_in(&root, &plain, &server, prior_states).unwrap();

    assert_eq!(server.browsers.get(), 2);
    assert_eq!(
        report.value.runs[0].auth_method,
        AuthMethod::InternalOAuthFlow
    );
}

#[test]
fn a_config_that_cannot_be_written_is_a_warning_and_the_login_stays() {
    let (_guard, root) = hall(&THREE, &linear());
    let taken = r#"{"mcpServers":{"acme-linear":{"command":"mine-server"}}}"#;
    crate::infra::fs::write_text(&root.join(".mcp.json"), taken).unwrap();
    let server = fake(true, Some("rt"));

    let report = auth_in(
        &root,
        &input("linear", None, false, false),
        &server,
        prior_states,
    )
    .unwrap();

    assert_eq!(codes(&report), ["mcp.config_not_written"]);
    let layout = Layout::at(root.clone());
    assert!(mcp_tokens::read(&layout, "linear").unwrap().is_some());
    let read = |file: &str| {
        crate::infra::fs::read_text(&root.join(file))
            .unwrap()
            .unwrap()
    };
    assert_eq!(read(".mcp.json"), taken);
    assert!(read("opencode.json").contains("acme-linear"));
}
