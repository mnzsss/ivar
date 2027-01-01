use super::*;
use crate::test_support::store_mcp_token;

// -- doctor ---------------------------------------------------------------

#[test]
fn doctor_finds_nothing_in_a_healthy_hall() {
    let (_guard, root) = hall_with_repo();
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    let report = doctor(&ctx).unwrap();

    assert_eq!(problems(&report.value), Vec::<&str>::new());
}

#[test]
fn doctor_never_runs_t3_for_a_hall_that_does_not_list_it() {
    let (_guard, root) = hall_with_repo();
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    let fake = FakeT3::install(&root);
    let _t3 = fake_t3_on_this_thread(&fake);

    let report = doctor(&ctx).unwrap();

    assert_eq!(problems(&report.value), Vec::<&str>::new());
    assert_eq!(fake.log(), "");
}

#[test]
fn doctor_is_clean_when_t3_answers() {
    let (_guard, root) = hall_with_repo();
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    enable_t3_host(&root, Provider::ClaudeCode);
    let fake = FakeT3::install(&root);
    let _t3 = fake_t3_on_this_thread(&fake);

    let report = doctor(&ctx).unwrap();

    assert_eq!(problems(&report.value), Vec::<&str>::new());
    assert!(fake.log().starts_with("--version\nproject remove "));
}

#[test]
fn doctor_reports_an_outdated_t3_and_runs_no_project_command() {
    let (_guard, root) = hall_with_repo();
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    enable_t3_host(&root, Provider::ClaudeCode);
    let fake = FakeT3::install(&root);
    let _t3 =
        crate::test_support::redirect_t3(fake_t3_command(&fake).env("T3_FAKE_VERSION", "0.0.45"));

    let findings = doctor(&ctx).unwrap().value.findings;

    let finding = findings
        .iter()
        .find(|finding| finding.code == "t3.version_unsupported")
        .expect("an outdated t3 is reported");
    assert!(finding.message.contains("v0.0.45"));
    assert!(finding.fix.action.contains("T3CODE_CLI_PATH"));
    assert_eq!(fake.log(), "--version\n");
}

#[test]
fn doctor_names_an_unreachable_t3_server_and_a_missing_t3_binary() {
    let (_guard, root) = hall_with_repo();
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    enable_t3_host(&root, Provider::ClaudeCode);
    let fake = FakeT3::install(&root);

    {
        let _t3 = crate::test_support::redirect_t3(fake_t3_command(&fake).env("T3_FAKE_FAIL", "1"));
        let findings = doctor(&ctx).unwrap().value.findings;
        let finding = findings
            .iter()
            .find(|finding| finding.code == "t3.server_unreachable")
            .expect("an unanswered probe is reported");
        assert!(
            finding
                .message
                .contains("DesktopAppRequestFailedError: fake failure")
        );
        assert!(finding.fix.action.contains("Start the T3 Code desktop app"));
    }
    {
        let _gone =
            crate::test_support::redirect_t3(crate::infra::proc::Command::new("/nonexistent/t3"));
        let findings = doctor(&ctx).unwrap().value.findings;
        assert!(
            findings
                .iter()
                .any(|finding| finding.code == "t3.binary_missing")
        );
    }
}

// -- doctor: in-flight run receipts ---------------------------------------

#[test]
fn doctor_names_an_active_run_whose_coordinating_session_is_gone() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    init(
        &ctx,
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: Some("acme".to_owned()),
            provider: None,
            git: false,
            origin: None,
        },
    )
    .unwrap();
    feature_create(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    let feature = FeatureName::new("checkout").unwrap();
    RunReceipt::start(
        RunId::new("00000000-0000-0000-0000-000000000001").unwrap(),
        feature.clone(),
        "plans/checkout/plan.md",
        "fingerprint",
        RunBaseline::default(),
        SessionId::new("00000000-0000-0000-0000-000000000002").unwrap(),
        Provider::ClaudeCode,
        None,
        "2026-01-01T00:00:00Z",
    )
    .write(&layout)
    .unwrap();
    // No session View Dir exists — the coordinator is dead.

    let report = doctor(&ctx).unwrap();

    let finding = finding(&report.value, "execute.run_orphaned");
    assert!(
        finding.message.contains("checkout"),
        "was: {}",
        finding.message
    );
    assert!(
        finding.fix.action.contains("--resume") && finding.fix.action.contains("--restart"),
        "the fix must offer resume and restart: {}",
        finding.fix.action
    );
}

#[test]
fn doctor_says_nothing_about_an_active_run_with_a_live_session() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    init(
        &ctx,
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: Some("acme".to_owned()),
            provider: None,
            git: false,
            origin: None,
        },
    )
    .unwrap();
    feature_create(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    let feature = FeatureName::new("checkout").unwrap();
    let session = SessionId::new("00000000-0000-0000-0000-000000000002").unwrap();
    RunReceipt::start(
        RunId::new("00000000-0000-0000-0000-000000000001").unwrap(),
        feature.clone(),
        "plans/checkout/plan.md",
        "fingerprint",
        RunBaseline::default(),
        session.clone(),
        Provider::ClaudeCode,
        None,
        "2026-01-01T00:00:00Z",
    )
    .write(&layout)
    .unwrap();
    fs::ensure_dir(&layout.feature_session(&feature, &session)).unwrap();

    let report = doctor(&ctx).unwrap();

    assert!(
        report
            .value
            .findings
            .iter()
            .all(|finding| finding.code != "execute.run_orphaned"),
        "a live coordinator must not be reported orphaned: {:?}",
        report.value.findings
    );
}

#[test]
fn doctor_reports_working_docs_in_legacy_locations() {
    let (_guard, root) = hall_with_repo();
    let ctx = Ctx::new(root.clone());

    // Create legacy plans/<feature>/ directory with an SPDD artifact
    let legacy_plan_dir = root.join("plans/checkout");
    fs::ensure_dir(&legacy_plan_dir).unwrap();
    fs::write_text(&legacy_plan_dir.join("plan.md"), "# Plan\n").unwrap();

    // Create legacy docs/<feature>/discovery.md
    let legacy_docs_dir = root.join("docs/checkout");
    fs::ensure_dir(&legacy_docs_dir).unwrap();
    fs::write_text(&legacy_docs_dir.join("discovery.md"), "# Discovery\n").unwrap();

    let report = doctor(&ctx).unwrap();

    let legacy_findings: Vec<_> = report
        .value
        .findings
        .iter()
        .filter(|f| f.code == "hall.working_docs_legacy_location")
        .collect();

    assert!(
        !legacy_findings.is_empty(),
        "expected hall.working_docs_legacy_location findings, got: {:?}",
        report.value.findings
    );
    for finding in &legacy_findings {
        assert!(
            finding.fix.action.contains(".ivar/features/"),
            "fix must guide user to .ivar/features/: {}",
            finding.fix.action
        );
    }
}

#[test]
fn doctor_ignores_topic_docs_directories() {
    let (_guard, root) = hall_with_repo();
    let ctx = Ctx::new(root.clone());

    // Topic doc directories under docs/ (memory, repo-relations) are not legacy feature docs
    for topic in ["memory", "repo-relations"] {
        let topic_dir = root.join(format!("docs/{topic}"));
        fs::ensure_dir(&topic_dir).unwrap();
        fs::write_text(&topic_dir.join("overview.md"), "# Overview\n").unwrap();
    }

    let report = doctor(&ctx).unwrap();

    assert!(
        report
            .value
            .findings
            .iter()
            .all(|f| f.code != "hall.working_docs_legacy_location"),
        "topic docs must not be flagged as legacy working docs: {:?}",
        report.value.findings
    );
}

fn proxied_figma() -> McpServerDef {
    // The URL `store_mcp_token` issues its token for.
    McpServerDef::new("figma", "http")
        .url("https://figma.test/mcp")
        .oauth(McpOauth::public("cid"))
}

#[test]
fn doctor_diagnoses_a_proxied_server_once_whatever_the_providers() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    init(&ctx, &fresh_input()).unwrap();
    let updated = Manifest::read(&Layout::at(root))
        .unwrap()
        .unwrap()
        .with_providers(Providers::new(
            vec![Provider::ClaudeCode, Provider::Codex],
            Provider::ClaudeCode,
        ))
        .unwrap()
        .with_mcp_servers(vec![proxied_figma()])
        .unwrap();

    for state in [CredentialState::Missing, CredentialState::Expired] {
        let diagnoses =
            diagnose_mcp_auth(&updated, &|_: &McpServerDef, _: Provider, _: &str| state);

        let [finding] = diagnoses.as_slice() else {
            panic!("expected 1 finding, got {diagnoses:?}");
        };
        assert_eq!(finding.code, "mcp.auth_missing");
        assert_eq!(finding.message, "`figma` is not authenticated in the hall");
        assert_eq!(finding.fix.action, "Run `ivar mcp auth figma`.");
    }
}

#[test]
fn doctor_reads_a_proxied_server_from_the_hall_token_store() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    init(&ctx, &fresh_input()).unwrap();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let updated = manifest.with_mcp_servers(vec![proxied_figma()]).unwrap();
    Manifest::write(&layout, &updated).unwrap();
    let auth_findings = || {
        doctor(&ctx)
            .unwrap()
            .value
            .findings
            .iter()
            .filter(|finding| finding.code == "mcp.auth_missing")
            .count()
    };

    assert_eq!(auth_findings(), 1);
    store_mcp_token(&root, "figma", Some("refresh"), None);
    assert_eq!(auth_findings(), 0);
}

#[cfg(unix)]
#[test]
fn doctor_names_a_token_file_it_cannot_use_and_quotes_none_of_it() {
    use std::os::unix::fs::PermissionsExt;

    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    init(&ctx, &fresh_input()).unwrap();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let updated = manifest.with_mcp_servers(vec![proxied_figma()]).unwrap();
    Manifest::write(&layout, &updated).unwrap();
    let path = layout.mcp_tokens_dir().join("figma.json");
    let assert_reported = || {
        let findings = doctor(&ctx).unwrap().value.findings;
        let found: Vec<_> = findings
            .iter()
            .filter(|finding| finding.code == "mcp.token_unreadable")
            .collect();
        let [finding] = found.as_slice() else {
            panic!("expected 1 finding, got {findings:?}");
        };
        assert!(
            finding.message.contains(path.as_str()),
            "{}",
            finding.message
        );
        assert_eq!(
            finding.fix.action,
            "Run `ivar mcp auth figma --force` to re-create the file."
        );
        assert!(!format!("{finding:?}").contains("s3cret"), "{finding:?}");
    };

    store_mcp_token(&root, "figma", Some("s3cret"), None);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_reported();

    // A truncated file, owner-only again.
    crate::infra::fs::write_sensitive_atomic(&path, br#"{"refresh_token":"s3cret""#).unwrap();
    assert_reported();
}

#[test]
fn doctor_diagnoses_one_hall_login_for_a_server_marked_oauth_without_a_client() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    init(&ctx, &fresh_input()).unwrap();

    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let updated = manifest
        .with_mcp_servers(vec![
            McpServerDef::new("prisda", "http")
                .url("https://mcp.prisda.test/mcp")
                .auth(crate::domain::mcp::McpAuth::Oauth),
        ])
        .unwrap();

    let mock_state =
        |_: &McpServerDef, _: Provider, _: &str| -> CredentialState { CredentialState::Missing };

    // Every server is proxied, so one hall login serves every provider.
    let diagnoses = diagnose_mcp_auth(&updated, &mock_state);
    assert_eq!(diagnoses.len(), 1);
    assert_eq!(diagnoses[0].code, "mcp.auth_missing");
    assert_eq!(
        diagnoses[0].message,
        "`prisda` is not authenticated in the hall"
    );
    assert_eq!(diagnoses[0].fix.action, "Run `ivar mcp auth prisda`.");
}

#[test]
fn doctor_ignores_mcp_servers_not_requiring_auth() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    init(&ctx, &fresh_input()).unwrap();

    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let updated = manifest
        .with_mcp_servers(vec![
            McpServerDef::new("docs", "local").command("npx"),
            McpServerDef::new("sentry", "http").url("https://sentry.io/mcp"),
        ])
        .unwrap();

    let mock_state =
        |_: &McpServerDef, _: Provider, _: &str| -> CredentialState { CredentialState::Missing };

    let diagnoses = diagnose_mcp_auth(&updated, &mock_state);
    assert!(diagnoses.is_empty());
}

#[test]
fn doctor_reports_an_expired_key_of_a_server_with_no_declared_login() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    init(&ctx, &fresh_input()).unwrap();

    let layout = Layout::at(root);
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let updated = manifest
        .with_mcp_servers(vec![
            McpServerDef::new("keyed", "http").url("https://keyed.example/mcp"),
        ])
        .unwrap();

    let diagnoses = diagnose_mcp_auth(&updated, &|_: &McpServerDef, _: Provider, _: &str| {
        CredentialState::Expired
    });

    let [finding] = diagnoses.as_slice() else {
        panic!("expected 1 finding, got {diagnoses:?}");
    };
    assert_eq!(finding.code, "mcp.auth_missing");
    assert_eq!(
        finding.fix.action,
        "Run `ivar mcp auth keyed` or `ivar mcp auth keyed --token-stdin`."
    );
}

/// The codes a hall has to fix or look at: `info` findings, such as a
/// provider that declares no instruction size limit, are not problems.
fn problems(outcome: &DoctorOutcome) -> Vec<&'static str> {
    outcome
        .findings
        .iter()
        .filter(|f| f.severity != crate::domain::finding::Severity::Info)
        .map(|f| f.code)
        .collect()
}

#[test]
fn a_dead_capture_proxy_still_wired_into_settings_is_an_error() {
    use crate::domain::finding::Severity;
    use crate::store::capture_proxy_state::{self, ProxyState};
    let (_guard, root) = hall_with_repo();
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    let layout = Layout::at(root.clone());
    let url = "http://127.0.0.1:4242/tok";
    capture_proxy_state::write(
        &layout,
        &ProxyState {
            proxy_id: "0b6c9c1e-3b1f-4c9b-9d6e-1f2a3b4c5d6e".to_owned(),
            pid: u32::MAX,
            pid_start: None,
            port: 4242,
            base_url: url.to_owned(),
            started_at: "2026-12-14T00:00:00Z".to_owned(),
        },
    )
    .unwrap();
    let settings = root.join(".claude/settings.local.json");
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    std::fs::write(
        &settings,
        format!(r#"{{"env":{{"ANTHROPIC_BASE_URL":"{url}"}}}}"#),
    )
    .unwrap();

    let report = doctor(&ctx).unwrap();
    let finding = report
        .value
        .findings
        .iter()
        .find(|f| f.code == "context.capture_proxy_down")
        .unwrap();
    assert_eq!(finding.severity, Severity::Error);
    assert!(!finding.message.contains("tok"));

    std::fs::write(&settings, "{}").unwrap();
    let report = doctor(&ctx).unwrap();
    assert!(
        report
            .value
            .findings
            .iter()
            .all(|f| f.code != "context.capture_proxy_down")
    );
}
