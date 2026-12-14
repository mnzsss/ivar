#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::outcome::dropped_grants;
use super::support::declare_server;
use super::*;
use crate::action::mcp::{resolve_provider, resolve_server};
use crate::domain::mcp::CredentialState;
use crate::domain::mcp::McpServerDef;
use crate::error::Status;
use crate::error::WriteHuman;
use crate::store::layout::Layout;
use crate::store::manifest::{Manifest, Providers};
use crate::test_support::seeded_hall;
use std::collections::BTreeMap;

// -- resolve_server -----------------------------------------------------

#[test]
fn resolve_server_finds_a_declared_server_by_name() {
    let (_guard, root) = seeded_hall();
    declare_server(
        &root,
        McpServerDef::new("linear", "local").command("linear-mcp"),
    );
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();

    let server = resolve_server(&manifest, "linear").unwrap();
    assert_eq!(server.name, "linear");
}

#[test]
fn resolve_server_lists_the_declared_names_when_absent() {
    let (_guard, root) = seeded_hall();
    declare_server(
        &root,
        McpServerDef::new("linear", "local").command("linear-mcp"),
    );
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();

    let failure = resolve_server(&manifest, "figma").unwrap_err();
    assert_eq!(failure.status, Status::Blocked);
    assert_eq!(failure.code, "mcp.server_not_found");
    assert!(failure.expected.unwrap().contains("linear"));
}

#[test]
fn resolve_server_names_the_empty_case_when_none_are_declared() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();

    let failure = resolve_server(&manifest, "figma").unwrap_err();
    assert!(failure.expected.unwrap().contains("no servers declared"));
}

// -- resolve_provider -----------------------------------------------------

#[test]
fn resolve_provider_defaults_to_the_hall_default() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();

    assert_eq!(
        resolve_provider(&manifest, None).unwrap(),
        Provider::ClaudeCode
    );
}

#[test]
fn resolve_provider_honours_an_explicit_override() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();

    assert_eq!(
        resolve_provider(&manifest, Some("opencode")).unwrap(),
        Provider::OpenCode
    );
}

#[test]
fn resolve_provider_rejects_an_unknown_id() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();

    let failure = resolve_provider(&manifest, Some("bogus")).unwrap_err();
    assert_eq!(failure.status, Status::Blocked);
}

// -- auth(): the failure paths that never reach dispatch ---------------------

#[test]
fn auth_refuses_an_unknown_server_before_any_dispatch() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());

    let failure = auth(
        &ctx,
        &AuthInput {
            server: "figma".to_owned(),
            provider: None,
            all_providers: false,
            force: false,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "mcp.server_not_found");
}

#[test]
fn auth_refuses_an_unknown_provider_before_any_dispatch() {
    let (_guard, root) = seeded_hall();
    declare_server(
        &root,
        McpServerDef::new("linear", "local").command("linear-mcp"),
    );
    let ctx = Ctx::new(root.clone());

    let failure = auth(
        &ctx,
        &AuthInput {
            server: "linear".to_owned(),
            provider: Some("bogus".to_owned()),
            all_providers: false,
            force: false,
        },
    )
    .unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
}

#[test]
fn auth_refuses_an_unknown_server_for_all_providers_too() {
    // `--all-providers` still resolves the server before it ever touches the
    // provider loop — an unknown name is not "0 of N providers succeeded",
    // it is the same refusal as the single-provider form.
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());

    let failure = auth(
        &ctx,
        &AuthInput {
            server: "figma".to_owned(),
            provider: None,
            all_providers: true,
            force: false,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "mcp.server_not_found");
}

#[test]
fn all_providers_hall_lists_available_providers_in_declared_order() {
    // Grounds the ordering claim in the actual manifest a two-provider hall
    // produces — `auth`'s `.map` over this exact sequence is what makes
    // `--all-providers` "sequential, in order" rather than an assumption.
    let (_guard, root) = seeded_hall();
    let ctx = crate::action::Ctx::new(root.clone());
    crate::action::provider::add::add(
        &ctx,
        &crate::action::provider::add::AddInput {
            name: "opencode".to_owned(),
        },
    )
    .unwrap();

    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    assert_eq!(
        manifest.providers().available(),
        &[Provider::ClaudeCode, Provider::OpenCode]
    );
}

#[test]
fn provider_order_puts_claude_code_first_if_present() {
    let available = vec![Provider::OpenCode, Provider::ClaudeCode, Provider::Omp];
    let order = provider_order(&available);
    assert_eq!(
        order,
        vec![Provider::ClaudeCode, Provider::OpenCode, Provider::Omp]
    );
}

#[test]
fn provider_order_for_a_hall_listing_t3_never_probes_it_twice() {
    let owners: Vec<Provider> = Providers::new(
        vec![Provider::ClaudeCode, Provider::T3],
        Provider::ClaudeCode,
    )
    .config_owners()
    .collect();
    assert_eq!(provider_order(&owners), vec![Provider::ClaudeCode]);
}

#[test]
fn provider_order_preserves_order_if_claude_code_absent() {
    let available = vec![Provider::OpenCode, Provider::Omp];
    let order = provider_order(&available);
    assert_eq!(order, vec![Provider::OpenCode, Provider::Omp]);
}

// -- skip a provider that already holds a valid token -------------------------

fn input(all_providers: bool, force: bool) -> AuthInput {
    AuthInput {
        server: "linear".to_owned(),
        provider: None,
        all_providers,
        force,
    }
}

fn states(state: CredentialState) -> BTreeMap<Provider, CredentialState> {
    BTreeMap::from([(Provider::ClaudeCode, state)])
}

#[test]
fn only_an_authenticated_provider_is_skipped() {
    let skipped = |state| can_skip(&states(state), Provider::ClaudeCode);
    assert!(skipped(CredentialState::Authenticated));
    assert!(!skipped(CredentialState::Expired));
    assert!(!skipped(CredentialState::Missing));
    assert!(!skipped(CredentialState::Unknown));
}

#[test]
fn force_discards_the_probe_so_nothing_is_skipped() {
    let probe = |_: &Layout, _: &[Provider], _: &str, _: &McpServerDef| {
        states(CredentialState::Authenticated)
    };
    let layout = Layout::at(camino::Utf8PathBuf::from("/nonexistent"));
    let server = McpServerDef::new("linear", "local").command("linear-mcp");
    let forced = skip_states(
        &input(false, true),
        probe,
        &layout,
        &[Provider::ClaudeCode],
        "n",
        &server,
    );
    assert!(!can_skip(&forced, Provider::ClaudeCode));
    let unforced = skip_states(
        &input(false, false),
        probe,
        &layout,
        &[Provider::ClaudeCode],
        "n",
        &server,
    );
    assert!(can_skip(&unforced, Provider::ClaudeCode));
}

#[test]
fn a_provider_with_no_probed_state_is_not_skipped() {
    assert!(!can_skip(&BTreeMap::new(), Provider::ClaudeCode));
}

fn skip_all(
    _: &Layout,
    providers: &[Provider],
    _: &str,
    _: &McpServerDef,
) -> BTreeMap<Provider, CredentialState> {
    providers
        .iter()
        .map(|&p| (p, CredentialState::Authenticated))
        .collect()
}

fn no_login(
    _: &Layout,
    _: &Manifest,
    _: &McpServerDef,
    _: &str,
    _: Provider,
) -> Result<ProviderRun, flow::FlowFailure> {
    panic!("a local server never takes the internal flow")
}

#[test]
fn skipped_providers_leave_the_report_clean_in_both_modes() {
    let (_guard, root) = seeded_hall();
    declare_server(
        &root,
        McpServerDef::new("linear", "local").command("linear-mcp"),
    );
    let ctx = Ctx::new(root.clone());

    for all in [true, false] {
        let report = auth_with(&ctx, &input(all, false), skip_all, no_login).unwrap();
        assert!(report.is_clean());
        assert!(!report.value.runs.is_empty());
        for run in &report.value.runs {
            assert!(run.authenticated);
            assert_eq!(run.auth_method, AuthMethod::AlreadyAuthenticated);
            assert!(run.command.is_empty());
        }
        let mut human = Vec::new();
        report.value.write_human(&mut human).unwrap();
        assert!(
            String::from_utf8(human)
                .unwrap()
                .contains("already authenticated")
        );
    }
}

#[test]
fn a_skipped_run_is_never_reported_as_a_dropped_grant() {
    let runs = vec![super::dispatch::skipped_run(Provider::ClaudeCode)];
    let after = BTreeMap::from([(Provider::ClaudeCode, CredentialState::Missing)]);
    assert!(dropped_grants("linear", &runs, &after).is_empty());
}

#[test]
fn only_authenticated_providers_are_skipped_in_a_mixed_probe() {
    let (_guard, root) = seeded_hall();
    declare_server(
        &root,
        McpServerDef::new("linear", "local").command("linear-mcp"),
    );
    let ctx = Ctx::new(root.clone());
    let mixed = |_: &Layout, providers: &[Provider], _: &str, _: &McpServerDef| {
        providers
            .iter()
            .enumerate()
            .map(|(i, &p)| {
                let state = match i % 3 {
                    0 => CredentialState::Authenticated,
                    1 => CredentialState::Expired,
                    _ => CredentialState::Unknown,
                };
                (p, state)
            })
            .collect::<BTreeMap<_, _>>()
    };

    let report = auth_with(&ctx, &input(true, false), mixed, no_login).unwrap();
    let runs = &report.value.runs;
    assert!(!runs.is_empty());
    for (i, run) in runs.iter().enumerate() {
        let skipped = run.auth_method == AuthMethod::AlreadyAuthenticated;
        assert_eq!(skipped, i % 3 == 0, "{:?}", run.provider);
        assert_eq!(skipped, run.command.is_empty() && run.error.is_none());
    }
}
