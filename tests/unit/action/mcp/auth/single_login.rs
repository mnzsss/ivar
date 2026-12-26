//! One login per hall: a server ivar cannot log in to is one failure, never a
//! login per provider, and a stdio server needs no login.

use super::*;

#[test]
fn a_server_ivar_cannot_log_in_to_is_one_failure_not_a_login_per_provider() {
    let (_guard, root) = hall(&["claude-code", "opencode"], &clientless());
    let server = Fake {
        discovery_fails: true,
        ..fake(true, Some("rt"))
    };

    let failure = auth_in(
        &root,
        &input("chat", None, false, false),
        &server,
        none_probed,
    )
    .unwrap_err();

    assert_eq!(failure.code, "mcp.no_client");
    assert!(failure.what.contains("chat"), "{}", failure.what);
    assert!(
        failure
            .what
            .contains("mcp_oauth.discover_unexpected_status"),
        "{}",
        failure.what
    );
    assert_eq!(server.browsers.get(), 0);
    assert_eq!(oauth_client(&root), None);
    assert_key_hint(&failure, "chat");
}

fn assert_key_hint(failure: &Failure, server: &str) {
    let [hint] = failure.fix_actions.as_slice() else {
        panic!("expected one suggestion: {failure:?}");
    };
    assert_eq!(hint.code, "mcp.store_key");
    assert_eq!(
        hint.command.as_deref(),
        Some(format!("ivar mcp auth {server} --token-stdin").as_str())
    );
}

#[rstest::rstest]
#[case("mcp_oauth.discover_server", false)]
#[case("mcp_oauth.discover_metadata", false)]
#[case("mcp_oauth.read_body", false)]
#[case("mcp_oauth.register_client", false)]
#[case("mcp_oauth.discover_resource_metadata", true)]
fn the_key_is_suggested_only_when_the_server_answered(
    #[case] cause: &'static str,
    #[case] suggested: bool,
) {
    let failure = no_client("chat", &Failure::failed(cause, "why"));

    if suggested {
        assert_key_hint(&failure, "chat");
    } else {
        assert!(failure.fix_actions.is_empty(), "{failure:?}");
    }
}

#[test]
fn a_server_offering_no_client_is_one_failure_under_every_provider() {
    let (_guard, root) = hall(&["omp"], &clientless());
    let server = fake(false, Some("rt"));

    let failure = auth_in(
        &root,
        &input("chat", None, true, false),
        &server,
        none_probed,
    )
    .unwrap_err();

    assert_eq!(failure.code, "mcp.no_client");
    assert!(
        failure.what.contains("flow.no_client_id"),
        "{}",
        failure.what
    );
    assert_eq!(server.discoveries.get(), 1);
    assert_eq!(server.browsers.get(), 0);
    assert_eq!(oauth_client(&root), None);
}

#[test]
fn a_discovery_failure_is_a_failure_for_a_server_with_an_oauth_block() {
    let proxied = linear().oauth(McpOauth::public("cid"));
    let (_guard, root) = hall(&["claude-code"], &proxied);
    let server = Fake {
        discovery_fails: true,
        ..fake(true, Some("rt"))
    };

    let failure = auth_in(
        &root,
        &input("linear", None, false, false),
        &server,
        prior_states,
    )
    .unwrap_err();

    assert_eq!(failure.code, "mcp.no_client");
    assert!(
        failure
            .what
            .contains("mcp_oauth.discover_unexpected_status"),
        "{}",
        failure.what
    );
}

#[test]
fn a_stdio_server_needs_no_login() {
    let files = McpServerDef::new("files", "local").command("npx");
    let (_guard, root) = hall(&["claude-code", "opencode"], &files);
    let server = fake(true, Some("rt"));

    let report = auth_in(
        &root,
        &input("files", None, true, false),
        &server,
        prior_states,
    )
    .unwrap();

    assert_eq!(
        providers_of(&report),
        [Provider::ClaudeCode, Provider::OpenCode]
    );
    assert!(report.value.runs.iter().all(|run| matches!(
        run.preregistration,
        Preregistration::NoAuthRequired
    ) && run.authenticated));
    assert_eq!(server.browsers.get(), 0);
    assert_eq!(server.discoveries.get(), 0);
}
