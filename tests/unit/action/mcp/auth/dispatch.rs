#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::action::mcp::auth::support::declare_server;
use crate::store::manifest::Manifest;
use crate::test_support::seeded_hall;

// -- auth_command -----------------------------------------------------------

#[test]
fn auth_command_is_claude_mcp_login_for_claude_code() {
    let command = auth_command(Provider::ClaudeCode, ["mcp", "login"], "acme-figma");
    assert_eq!(command.display(), "claude mcp login acme-figma");
}

#[test]
fn auth_command_is_opencode_mcp_auth_for_opencode() {
    let command = auth_command(Provider::OpenCode, ["mcp", "auth"], "acme-figma");
    assert_eq!(command.display(), "opencode mcp auth acme-figma");
}

#[test]
fn auth_command_is_claude_mcp_login_for_t3_because_t3_hosts_claude_code() {
    let command = auth_command(Provider::T3, ["mcp", "login"], "acme-figma");
    assert_eq!(command.display(), "claude mcp login acme-figma");
}

/// `omp` has no `mcp` subcommand at all (measured against omp/18.1.8; its
/// credential surface is `omp auth-broker`). The refusal has to name that,
/// not launch: an operator reading "launch is not yet configured" after
/// running `ivar mcp auth` would go looking in the wrong place.
#[test]
fn a_provider_without_an_mcp_login_command_has_no_subcommand_to_dispatch() {
    assert_eq!(crate::providers::login_subcommand(Provider::Omp), None);
    assert_eq!(
        crate::providers::login_subcommand(Provider::ClaudeCode),
        Some(["mcp", "login"])
    );
    assert_eq!(
        crate::providers::login_subcommand(Provider::OpenCode),
        Some(["mcp", "auth"])
    );
}

#[test]
fn omp_takes_the_internal_flow_for_any_http_server() {
    let figma_server = McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp");
    let linear_server = McpServerDef::new("linear", "http").url("https://mcp.linear.app/mcp");

    // omp has no  subcommand, so the internal flow is its only path.
    assert!(provider_is_internal_flow(Provider::Omp, &figma_server));
    assert!(provider_is_internal_flow(Provider::Omp, &linear_server));
    assert_eq!(crate::providers::login_subcommand(Provider::Omp), None);
}

#[test]
fn omp_without_a_url_has_no_server_to_discover() {
    let local_server = McpServerDef::new("fs", "local").command("npx");
    assert!(!provider_is_internal_flow(Provider::Omp, &local_server));
}

#[test]
fn the_other_providers_keep_their_own_login_commands() {
    let figma_server = McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp");
    let linear_server = McpServerDef::new("linear", "http").url("https://mcp.linear.app/mcp");

    // OpenCode: internal flow only where its own registration is refused.
    assert!(provider_is_internal_flow(Provider::OpenCode, &figma_server));
    assert!(!provider_is_internal_flow(
        Provider::OpenCode,
        &linear_server
    ));

    // Claude Code: never the internal flow.
    assert!(!provider_is_internal_flow(
        Provider::ClaudeCode,
        &figma_server
    ));
    assert!(!provider_is_internal_flow(
        Provider::ClaudeCode,
        &linear_server
    ));
}

// -- login_failed -----------------------------------------------------------

#[test]
fn login_failed_names_the_exit_code() {
    let failure = login_failed("claude mcp login acme-figma", Some(1));
    assert_eq!(failure.code, "mcp.auth_failed");
    assert!(failure.what.contains("exited 1"));
}

#[test]
fn login_failed_names_a_signal_death() {
    let failure = login_failed("claude mcp login acme-figma", None);
    assert!(failure.what.contains("killed by a signal"));
}

// -- require_codex_trust ----------------------------------------------------

#[test]
fn an_untrusted_hall_refuses_codex_login_with_the_trust_code() {
    let failure = require_codex_trust(Provider::Codex, || {
        Err(Failure::blocked("harness.codex_project_untrusted", "no"))
    })
    .unwrap_err();
    assert_eq!(failure.code, "harness.codex_project_untrusted");
}

#[test]
fn a_trusted_hall_lets_codex_login_go_on() {
    require_codex_trust(Provider::Codex, || Ok(())).unwrap();
}

#[test]
fn other_providers_never_consult_codex_trust() {
    for provider in [
        Provider::ClaudeCode,
        Provider::OpenCode,
        Provider::Omp,
        Provider::T3,
    ] {
        require_codex_trust(provider, || panic!("trust consulted for {provider}")).unwrap();
    }
}

// -- the harness path registers no client -----------------------------------

#[test]
fn a_fallback_leg_for_a_figma_host_registers_no_client() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let server = McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp");
    declare_server(&root, server.clone());
    let config = layout.mcp_config(&Provider::ClaudeCode);
    crate::action::mcp::auth::flow::rematerialise_mcp(&layout, Provider::ClaudeCode).unwrap();
    let before = crate::infra::fs::read_text(&config).unwrap().unwrap();
    let refusal = Failure::failed("mcp_oauth.discover_unexpected_status", "503");

    // The runner stands for the harness's login command: nothing is spawned.
    attempt(
        &layout,
        &server,
        "acme-figma",
        Provider::ClaudeCode,
        Some(&refusal),
        |command| {
            assert_eq!(command.display(), "claude mcp login acme-figma");
            Ok(Some(1))
        },
    );

    let manifest = Manifest::read(&layout).unwrap().unwrap();
    assert!(manifest.mcp_servers().first().unwrap().oauth.is_none());
    let after = crate::infra::fs::read_text(&config).unwrap().unwrap();
    assert_eq!(after, before);
    assert!(after.contains("https://mcp.figma.com/mcp"), "{after}");
}
