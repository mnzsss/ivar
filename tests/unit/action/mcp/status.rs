#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;

use crate::action::mcp::status::{
    LiveStates, StateSource, StatusInput, StatusOutcome, StatusRow, apply_live, local_rows,
    status_report, status_with,
};
use crate::domain::mcp::{CredentialState, McpAuth, McpOauth, McpServerDef};
use crate::domain::provider::Provider;
use crate::error::{Report, WriteHuman};
use crate::store::layout::Layout;
use crate::store::manifest::{Manifest, Providers};
use crate::test_support::{seeded_hall, store_mcp_token};

#[test]
fn local_rows_builds_matrix_respecting_auth_requirement() {
    let hall = "acme";
    let local_server = McpServerDef::new("docs", "local").command("npx");
    let http_no_oauth = McpServerDef::new("sentry", "http").url("https://sentry.io/mcp");
    let http_oauth = McpServerDef::new("figma", "http")
        .url("https://mcp.figma.com/mcp")
        .oauth(McpOauth::public("cid"));

    let servers = vec![&local_server, &http_no_oauth, &http_oauth];
    let providers = vec![Provider::ClaudeCode, Provider::OpenCode];

    let mock_state = |_: &McpServerDef, p: Provider, name: &str| -> CredentialState {
        if name == "acme-figma" && p == Provider::ClaudeCode {
            CredentialState::Authenticated
        } else {
            CredentialState::Missing
        }
    };

    let rows = local_rows(hall, &servers, &providers, &mock_state);
    let [r0, r1, r2, _r3, r4, r5] = rows.as_slice() else {
        panic!("expected 6 rows, got {}", rows.len());
    };

    // docs: local -> NotApplicable for all providers
    assert_eq!(r0.server, "docs");
    assert_eq!(r0.provider, Provider::ClaudeCode);
    assert_eq!(r0.state, CredentialState::NotApplicable);
    assert_eq!(r0.source, StateSource::Local);

    assert_eq!(r1.server, "docs");
    assert_eq!(r1.provider, Provider::OpenCode);
    assert_eq!(r1.state, CredentialState::NotApplicable);

    // sentry: http w/o oauth -> NotRequired
    assert_eq!(r2.server, "sentry");
    assert_eq!(r2.provider, Provider::ClaudeCode);
    assert_eq!(r2.state, CredentialState::NotRequired);

    // figma: http w/ oauth -> uses mock_state
    assert_eq!(r4.server, "figma");
    assert_eq!(r4.provider, Provider::ClaudeCode);
    assert_eq!(r4.state, CredentialState::Authenticated);

    assert_eq!(r5.server, "figma");
    assert_eq!(r5.provider, Provider::OpenCode);
    assert_eq!(r5.state, CredentialState::Missing);
}

#[test]
fn local_rows_reads_the_credential_of_a_server_marked_oauth_without_a_client() {
    let marked = McpServerDef::new("prisda", "http")
        .url("https://mcp.prisda.test/mcp")
        .auth(McpAuth::Oauth);
    let servers = vec![&marked];
    let providers = vec![Provider::ClaudeCode, Provider::OpenCode];
    let state_of = |server: &McpServerDef, p: Provider, name: &str| -> CredentialState {
        assert_eq!(name, "acme-prisda");
        assert_eq!(server.url.as_deref(), Some("https://mcp.prisda.test/mcp"));
        if p == Provider::ClaudeCode {
            CredentialState::Expired
        } else {
            CredentialState::Missing
        }
    };

    let rows = local_rows("acme", &servers, &providers, &state_of);

    let states: Vec<CredentialState> = rows.iter().map(|r| r.state).collect();
    assert_eq!(
        states,
        vec![CredentialState::Expired, CredentialState::Missing]
    );
}

#[test]
fn apply_live_updates_eligible_rows() {
    let mut rows = vec![
        StatusRow {
            server: "docs".to_owned(),
            materialised_name: "acme-docs".to_owned(),
            provider: Provider::ClaudeCode,
            state: CredentialState::NotApplicable,
            source: StateSource::Local,
        },
        StatusRow {
            server: "figma".to_owned(),
            materialised_name: "acme-figma".to_owned(),
            provider: Provider::ClaudeCode,
            state: CredentialState::Missing,
            source: StateSource::Local,
        },
    ];

    let mut live_map = BTreeMap::new();
    let mut claude_entries = BTreeMap::new();
    claude_entries.insert("acme-figma".to_owned(), CredentialState::Authenticated);
    live_map.insert(Provider::ClaudeCode, claude_entries);

    apply_live(&mut rows, &live_map, &[]);

    let [r0, r1] = rows.as_slice() else {
        panic!("expected 2 rows, got {}", rows.len());
    };

    // docs stays Local / NotApplicable
    assert_eq!(r0.source, StateSource::Local);
    assert_eq!(r0.state, CredentialState::NotApplicable);

    // figma becomes Live / Authenticated
    assert_eq!(r1.source, StateSource::Live);
    assert_eq!(r1.state, CredentialState::Authenticated);
}

#[test]
fn apply_live_retains_local_when_provider_absent_and_marks_server_absent_as_unknown() {
    let mut rows = vec![
        StatusRow {
            server: "figma".to_owned(),
            materialised_name: "acme-figma".to_owned(),
            provider: Provider::ClaudeCode,
            state: CredentialState::Authenticated,
            source: StateSource::Local,
        },
        StatusRow {
            server: "omp-server".to_owned(),
            materialised_name: "acme-omp-server".to_owned(),
            provider: Provider::Omp,
            state: CredentialState::Authenticated,
            source: StateSource::Local,
        },
    ];

    let mut live_map = BTreeMap::new();
    live_map.insert(Provider::ClaudeCode, BTreeMap::new());

    apply_live(&mut rows, &live_map, &[]);

    let [r0, r1] = rows.as_slice() else {
        panic!("expected 2 rows, got {}", rows.len());
    };

    assert_eq!(r0.source, StateSource::Live);
    assert_eq!(r0.state, CredentialState::Unknown);

    assert_eq!(r1.source, StateSource::Local);
    assert_eq!(r1.state, CredentialState::Authenticated);
}

#[test]
fn status_report_generates_warnings_for_attention_states() {
    let rows = vec![
        StatusRow {
            server: "figma".to_owned(),
            materialised_name: "acme-figma".to_owned(),
            provider: Provider::ClaudeCode,
            state: CredentialState::Missing,
            source: StateSource::Local,
        },
        StatusRow {
            server: "linear".to_owned(),
            materialised_name: "acme-linear".to_owned(),
            provider: Provider::OpenCode,
            state: CredentialState::Authenticated,
            source: StateSource::Local,
        },
    ];

    let report = status_report(rows, &[]);
    assert!(!report.is_clean());
    let [warning] = report.warnings.as_slice() else {
        panic!("expected 1 warning, got {:?}", report.warnings);
    };
    assert_eq!(warning.code, "mcp.auth_needs_attention");
    assert_eq!(warning.subject.as_str(), "figma/claude-code");
    assert_eq!(
        warning.what.as_str(),
        "`figma` is missing for claude-code; run `ivar mcp auth figma --provider claude-code`"
    );
}

#[test]
fn status_report_unknown_suggests_live_not_auth() {
    let rows = vec![StatusRow {
        server: "linear".to_owned(),
        materialised_name: "acme-linear".to_owned(),
        provider: Provider::Codex,
        state: CredentialState::Unknown,
        source: StateSource::Local,
    }];
    let report = status_report(rows, &[]);
    let [warning] = report.warnings.as_slice() else {
        panic!("expected 1 warning, got {:?}", report.warnings);
    };
    assert_eq!(warning.code, "mcp.auth_needs_attention");
    assert!(warning.what.as_str().contains("--live"));
    assert!(!warning.what.as_str().contains("ivar mcp auth"));
}

#[test]
fn no_token_or_secret_appears_in_serialized_or_debug_output() {
    let row = StatusRow {
        server: "figma".to_owned(),
        materialised_name: "acme-figma".to_owned(),
        provider: Provider::ClaudeCode,
        state: CredentialState::Authenticated,
        source: StateSource::Local,
    };
    let outcome = StatusOutcome { rows: vec![row] };

    let json_str = serde_json::to_string(&outcome).expect("serialize outcome to json");
    let debug_str = format!("{outcome:?}");

    // Verify no secret substrings or token fields exist in data structures
    assert!(!json_str.contains("secret"));
    assert!(!json_str.contains("token"));
    assert!(!debug_str.contains("secret"));
}

#[test]
fn table_rendering_formats_kebab_case_and_aligns_long_server_names() {
    let rows = vec![
        StatusRow {
            server: "cloudflare-observability".to_owned(),
            materialised_name: "acme-cloudflare-observability".to_owned(),
            provider: Provider::ClaudeCode,
            state: CredentialState::NotApplicable,
            source: StateSource::Local,
        },
        StatusRow {
            server: "figma".to_owned(),
            materialised_name: "acme-figma".to_owned(),
            provider: Provider::OpenCode,
            state: CredentialState::Authenticated,
            source: StateSource::Live,
        },
    ];

    let outcome = StatusOutcome { rows };
    let mut buf = Vec::new();
    let res = outcome.write_human(&mut buf);
    assert!(res.is_ok());

    let stripped = anstream::adapter::strip_str(&String::from_utf8(buf).unwrap()).to_string();
    assert_eq!(
        stripped,
        "SERVER                    PROVIDER     STATE (SOURCE)\ncloudflare-observability  claude-code  not-applicable\nfigma                     opencode     authenticated (live)\n"
    );
}

#[test]
fn status_lists_no_row_for_a_hosted_provider() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let ctx = crate::action::Ctx::new(root.clone());
    crate::action::provider::add::add(
        &ctx,
        &crate::action::provider::add::AddInput {
            name: "t3".to_owned(),
        },
    )
    .unwrap();
    let layout = crate::store::layout::Layout::at(root);
    let manifest = crate::store::manifest::Manifest::read(&layout)
        .unwrap()
        .unwrap();
    let with_server = manifest
        .with_mcp_servers(vec![McpServerDef::new("docs", "local").command("npx")])
        .unwrap();
    crate::store::manifest::Manifest::write(&layout, &with_server).unwrap();

    let report = crate::action::mcp::status::status(
        &ctx,
        &crate::action::mcp::status::StatusInput {
            server: None,
            provider: None,
            live: false,
        },
    )
    .unwrap();

    let providers: Vec<Provider> = report.value.rows.iter().map(|row| row.provider).collect();
    assert_eq!(providers, vec![Provider::ClaudeCode]);
}

// -- a proxied server ------------------------------------------------------

fn linear() -> McpServerDef {
    McpServerDef::new("linear", "http")
        .url("https://linear.test/mcp")
        .oauth(McpOauth::public("cid"))
}

/// A hall listing claude-code and codex, with one proxied server, one that
/// logs in per provider and one stdio server.
fn proxied_hall() -> (tempfile::TempDir, camino::Utf8PathBuf) {
    let (guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout)
        .unwrap()
        .unwrap()
        .with_providers(Providers::new(
            vec![Provider::ClaudeCode, Provider::Codex],
            Provider::ClaudeCode,
        ))
        .unwrap()
        .with_mcp_servers(vec![
            linear(),
            McpServerDef::new("slack", "http")
                .url("https://slack.test/mcp")
                .auth(McpAuth::Oauth),
            McpServerDef::new("docs", "local").command("npx"),
        ])
        .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    (guard, root)
}

fn report_of(
    root: &camino::Utf8Path,
    server: Option<&str>,
    provider: Option<&str>,
    live: bool,
    probe: &dyn Fn(Provider, &camino::Utf8Path) -> LiveStates,
) -> Report<StatusOutcome> {
    let input = StatusInput {
        server: server.map(str::to_owned),
        provider: provider.map(str::to_owned),
        live,
    };
    status_with(&crate::action::Ctx::new(root.to_path_buf()), &input, probe).unwrap()
}

fn no_probe(provider: Provider, _: &camino::Utf8Path) -> LiveStates {
    panic!("no harness probe expected, got one for {}", provider.id())
}

fn states(report: &Report<StatusOutcome>) -> Vec<(CredentialState, StateSource)> {
    report
        .value
        .rows
        .iter()
        .map(|row| (row.state, row.source))
        .collect()
}

#[test]
fn every_provider_of_a_proxied_server_carries_the_hall_state_in_the_same_shape() {
    let (_guard, root) = proxied_hall();
    // Past its expiry and refreshable: no harness store could say this.
    store_mcp_token(&root, "linear", Some("refresh"), Some(1.0));

    let report = report_of(&root, Some("linear"), None, false, &no_probe);

    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(
        states(&report),
        [(CredentialState::Authenticated, StateSource::Local); 2]
    );
    let json = serde_json::to_value(&report.value).unwrap();
    let mut keys: Vec<&String> = json["rows"][0].as_object().unwrap().keys().collect();
    keys.sort();
    assert_eq!(
        keys,
        ["materialised_name", "provider", "server", "source", "state"]
    );
    assert_eq!(json["rows"][1]["state"], "authenticated");
    assert_eq!(json["rows"][1]["source"], "local");
}

#[rstest::rstest]
#[case::missing(None, "missing")]
#[case::expired(Some(1.0), "expired")]
fn an_unusable_hall_token_warns_once_and_names_no_provider(
    #[case] expires_at: Option<f64>,
    #[case] state: &str,
) {
    let (_guard, root) = proxied_hall();
    if expires_at.is_some() {
        store_mcp_token(&root, "linear", None, expires_at);
    }

    let report = report_of(&root, Some("linear"), None, false, &no_probe);

    assert_eq!(report.value.rows.len(), 2);
    let [warning] = report.warnings.as_slice() else {
        panic!("expected 1 warning, got {:?}", report.warnings);
    };
    assert_eq!(warning.code, "mcp.auth_needs_attention");
    assert_eq!(warning.subject, "linear");
    assert_eq!(
        warning.what,
        format!("`linear` is {state} in the hall; run `ivar mcp auth linear`")
    );
}

#[test]
fn an_unreadable_hall_token_never_suggests_live() {
    let row = |provider| StatusRow {
        server: "linear".to_owned(),
        materialised_name: "acme-linear".to_owned(),
        provider,
        state: CredentialState::Unknown,
        source: StateSource::Local,
    };
    let linear = linear();

    let report = status_report(
        vec![row(Provider::ClaudeCode), row(Provider::Codex)],
        &[&linear],
    );

    let [warning] = report.warnings.as_slice() else {
        panic!("expected 1 warning, got {:?}", report.warnings);
    };
    assert_eq!(
        warning.what,
        "`linear`'s token in `.ivar/secrets/mcp-tokens/` could not be read; run `ivar mcp auth linear` to replace it"
    );
}

#[test]
fn live_reads_the_hall_for_a_proxied_server_and_probes_for_the_others() {
    let (_guard, root) = proxied_hall();
    store_mcp_token(&root, "linear", Some("refresh"), None);
    let probed = std::cell::RefCell::new(Vec::new());
    let probe = |provider: Provider, _: &camino::Utf8Path| -> LiveStates {
        probed.borrow_mut().push(provider);
        Some(Ok(BTreeMap::from([
            ("acme-linear".to_owned(), CredentialState::Missing),
            ("acme-slack".to_owned(), CredentialState::Authenticated),
        ])))
    };

    let report = report_of(&root, None, Some("codex"), true, &probe);

    assert_eq!(
        states(&report),
        [
            (CredentialState::Authenticated, StateSource::Local),
            (CredentialState::Authenticated, StateSource::Live),
            (CredentialState::NotApplicable, StateSource::Local),
        ]
    );
    assert_eq!(*probed.borrow(), [Provider::Codex]);
}

#[test]
fn live_runs_no_probe_for_a_proxied_server() {
    let (_guard, root) = proxied_hall();

    let report = report_of(&root, Some("linear"), None, true, &no_probe);

    assert_eq!(
        states(&report),
        [(CredentialState::Missing, StateSource::Local); 2]
    );
}
