// tests/unit/providers/mod.rs
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use crate::domain::guard::GuardDecision;
use crate::domain::provider::Provider;
use crate::providers::{self, Capabilities};

#[test]
fn launch_contract_returns_correct_binary_and_capabilities_for_all_providers() {
    let claude = providers::launch_contract(Provider::ClaudeCode);
    assert_eq!(claude.binary, "claude");
    assert_eq!(
        claude.capabilities,
        Capabilities {
            supports_resume: true,
            supports_review: true,
            interactive: true,
            initial_prompt: true,
            resume_prompt: true,
        }
    );

    let opencode = providers::launch_contract(Provider::OpenCode);
    assert_eq!(opencode.binary, "opencode");
    assert_eq!(
        opencode.capabilities,
        Capabilities {
            supports_resume: true,
            supports_review: false,
            interactive: true,
            initial_prompt: true,
            resume_prompt: false,
        }
    );

    let omp = providers::launch_contract(Provider::Omp);
    assert_eq!(omp.binary, "omp");
    assert_eq!(
        omp.capabilities,
        Capabilities {
            supports_resume: true,
            supports_review: false,
            interactive: true,
            initial_prompt: true,
            resume_prompt: true,
        }
    );
}

#[test]
fn claude_code_fresh_start_and_resume_commands() {
    let fresh = providers::start_command(Provider::ClaudeCode, false, &[]).unwrap();
    assert!(fresh.display().starts_with("claude"));

    let resumed = providers::start_command(Provider::ClaudeCode, true, &[]).unwrap();
    let display = resumed.display();
    assert!(display.starts_with("claude"), "was: {display}");
    assert!(display.contains("--continue"), "was: {display}");
}

#[test]
fn opencode_fresh_start_and_resume_commands() {
    let fresh = providers::start_command(Provider::OpenCode, false, &[]).unwrap();
    assert_eq!(fresh.display(), "opencode");

    let resumed = providers::start_command(Provider::OpenCode, true, &[]).unwrap();
    let display = resumed.display();
    assert!(display.starts_with("opencode"), "was: {display}");
    assert!(display.contains("--continue"), "was: {display}");
}

#[test]
fn omp_fresh_start_and_resume_commands() {
    let fresh = providers::start_command(Provider::Omp, false, &[]).unwrap();
    assert_eq!(fresh.display(), "omp");

    let resumed = providers::start_command(Provider::Omp, true, &[]).unwrap();
    let display = resumed.display();
    assert!(display.starts_with("omp"), "was: {display}");
    assert!(display.contains("--continue"), "was: {display}");
}

/// `R-PROMPT-PROVIDERS`: each harness receives the prompt in its own native
/// form, as discrete argv, even when the text starts with `-`.
#[test]
fn every_provider_takes_an_initial_prompt_in_its_native_form() {
    let prompt = "-review the plan";

    assert_eq!(
        providers::initial_prompt_args(Provider::ClaudeCode, false, prompt).unwrap(),
        ["--", "-review the plan"]
    );
    assert_eq!(
        providers::initial_prompt_args(Provider::OpenCode, false, prompt).unwrap(),
        ["--prompt=-review the plan"]
    );
    assert_eq!(
        providers::initial_prompt_args(Provider::Omp, false, prompt).unwrap(),
        ["--", "-review the plan"]
    );
}

/// `R-PROMPT-UNSUPPORTED`: a harness that cannot take an initial prompt is
/// refused with a fix that opens the session without one.
#[test]
fn a_harness_without_initial_prompt_is_refused_with_a_fix() {
    let contract = providers::LaunchContract {
        binary: "silent",
        capabilities: Capabilities {
            supports_resume: true,
            supports_review: false,
            interactive: true,
            initial_prompt: false,
            resume_prompt: true,
        },
    };

    let failure = providers::require_initial_prompt(contract, false).unwrap_err();

    assert_eq!(failure.code, "harness.no_initial_prompt");
    assert!(
        failure
            .fix_actions
            .iter()
            .any(|fix| fix.code == "session.start_without_prompt")
    );
}

/// `R-PROMPT-RESUME`: OpenCode drops a prompt when it continues a
/// conversation, so a prompted resume is refused there and kept elsewhere.
#[test]
fn a_prompted_resume_is_refused_only_where_the_harness_drops_it() {
    let failure = providers::initial_prompt_args(Provider::OpenCode, true, "go").unwrap_err();
    assert_eq!(failure.code, "harness.no_resume_prompt");
    assert!(
        failure
            .fix_actions
            .iter()
            .any(|fix| fix.code == "session.start_without_resume_or_prompt")
    );

    assert_eq!(
        providers::initial_prompt_args(Provider::ClaudeCode, true, "go").unwrap(),
        ["--", "go"]
    );
    assert_eq!(
        providers::initial_prompt_args(Provider::Omp, true, "go").unwrap(),
        ["--", "go"]
    );
    assert_eq!(
        providers::initial_prompt_args(Provider::OpenCode, false, "go").unwrap(),
        ["--prompt=go"]
    );
}

// -- MCP allowlist (`--settings`) -----------------------------------------

/// The `enabledMcpjsonServers` value carried by the command's `--settings`
/// argument — the set of MCP servers Claude will treat as pre-approved.
fn approved_servers(command: &crate::infra::proc::Command) -> serde_json::Value {
    let args = command.arguments();
    let flag = args
        .iter()
        .position(|a| a == "--settings")
        .expect("claude argv must carry --settings");
    let raw = args.get(flag + 1).expect("--settings must carry a value");
    let settings: serde_json::Value =
        serde_json::from_str(raw).expect("--settings value must be valid JSON");
    settings
        .get("enabledMcpjsonServers")
        .cloned()
        .expect("--settings must carry enabledMcpjsonServers")
}

/// `R-CLAUDE-ALLOWLIST`: a fresh Claude start approves exactly the
/// hall-qualified servers it is given, and nothing else.
#[test]
fn claude_fresh_start_carries_the_allowlist_in_settings() {
    let allowlist = vec!["acme-figma".to_owned(), "acme-github".to_owned()];
    let command = providers::start_command(Provider::ClaudeCode, false, &allowlist).unwrap();

    assert_eq!(
        approved_servers(&command),
        serde_json::json!(["acme-figma", "acme-github"])
    );
}

/// The allowlist survives a resume: `--continue` and `--settings` are not
/// alternatives, so a resumed session approves the same servers.
#[test]
fn claude_resume_carries_continue_and_the_allowlist() {
    let allowlist = vec!["acme-figma".to_owned()];
    let command = providers::start_command(Provider::ClaudeCode, true, &allowlist).unwrap();

    assert!(command.arguments().iter().any(|a| a == "--continue"));
    assert_eq!(
        approved_servers(&command),
        serde_json::json!(["acme-figma"])
    );
}

/// `R-CLAUDE-EMPTY`: a hall declaring no MCP servers still passes the flag,
/// with an empty list. Omitting it would let Claude fall back to prompting
/// for project servers Ivar never declared.
#[test]
fn claude_empty_allowlist_still_passes_an_explicit_empty_list() {
    let command = providers::start_command(Provider::ClaudeCode, false, &[]).unwrap();

    assert_eq!(approved_servers(&command), serde_json::json!([]));
}

/// The allowlist is passed through as given: ordering is the caller's
/// responsibility, so the harness never silently reorders an approval set.
#[test]
fn claude_allowlist_is_passed_through_in_the_order_given() {
    let allowlist = vec![
        "acme-zeta".to_owned(),
        "acme-alpha".to_owned(),
        "acme-figma".to_owned(),
    ];
    let command = providers::start_command(Provider::ClaudeCode, false, &allowlist).unwrap();

    assert_eq!(
        approved_servers(&command),
        serde_json::json!(["acme-zeta", "acme-alpha", "acme-figma"])
    );
}

/// OpenCode and OMP argv are byte-identical regardless of the allowlist:
/// `--settings` is Claude's flag alone.
#[test]
fn other_providers_never_receive_settings() {
    let allowlist = vec!["acme-figma".to_owned()];
    for provider in [Provider::OpenCode, Provider::Omp] {
        for resume in [false, true] {
            let with = providers::start_command(provider, resume, &allowlist).unwrap();
            let without = providers::start_command(provider, resume, &[]).unwrap();
            assert_eq!(with.display(), without.display());
            assert!(!with.arguments().iter().any(|a| a == "--settings"));
        }
    }
}

#[test]
fn session_projections_for_all_providers() {
    use crate::providers::SessionProjection;
    use camino::Utf8PathBuf;

    // Claude Code projects only its commands catalog
    assert_eq!(
        providers::session_projections(Provider::ClaudeCode),
        vec![SessionProjection {
            hall_source: Utf8PathBuf::from(".claude/commands"),
            config_relative_dest: Utf8PathBuf::from("commands"),
        }]
    );

    // OpenCode projects only its commands catalog
    assert_eq!(
        providers::session_projections(Provider::OpenCode),
        vec![SessionProjection {
            hall_source: Utf8PathBuf::from(".opencode/commands"),
            config_relative_dest: Utf8PathBuf::from("commands"),
        }]
    );

    // OMP projects commands catalog, hooks/pre, and extensions
    assert_eq!(
        providers::session_projections(Provider::Omp),
        vec![
            SessionProjection {
                hall_source: Utf8PathBuf::from(".omp/commands"),
                config_relative_dest: Utf8PathBuf::from("commands"),
            },
            SessionProjection {
                hall_source: Utf8PathBuf::from(".omp/hooks/pre"),
                config_relative_dest: Utf8PathBuf::from("hooks/pre"),
            },
            SessionProjection {
                hall_source: Utf8PathBuf::from(".omp/extensions"),
                config_relative_dest: Utf8PathBuf::from("extensions"),
            },
        ]
    );

    // Codex has no project-level commands, so nothing is projected.
    assert_eq!(providers::session_projections(Provider::Codex), vec![]);
}

#[test]
fn user_home_from_resolution() {
    use camino::Utf8PathBuf;

    assert_eq!(
        providers::user_home_from(Some("/home/user".to_owned()), None, "linux").unwrap(),
        Utf8PathBuf::from("/home/user")
    );
    assert_eq!(
        providers::user_home_from(None, Some("C:\\Users\\User".to_owned()), "windows").unwrap(),
        Utf8PathBuf::from("C:\\Users\\User")
    );
    assert!(providers::user_home_from(None, None, "linux").is_err());
    assert!(providers::user_home_from(Some("relative/path".to_owned()), None, "linux").is_err());
}

#[test]
fn omp_and_opencode_parse_keep_args_and_the_agent_field() {
    for provider in [Provider::Omp, Provider::OpenCode] {
        let json = r#"{
            "tool": "read",
            "args": {"path": "/v/api/src/lib.rs", "filePath": "/v/api/src/lib.rs"},
            "cwd": "/v",
            "agent": "0-Explore"
        }"#;
        let (req, _cwd) = providers::parse_tool_request(provider, json).unwrap();
        assert_eq!(
            req.input,
            serde_json::json!({"path": "/v/api/src/lib.rs", "filePath": "/v/api/src/lib.rs"}),
            "{provider:?}"
        );
        assert_eq!(req.agent.as_deref(), Some("0-Explore"), "{provider:?}");
        assert_eq!(req.call_id, None, "{provider:?}");
    }
}

#[test]
fn omp_and_opencode_parse_without_agent_leave_it_none() {
    for provider in [Provider::Omp, Provider::OpenCode] {
        let json = r#"{"tool": "read", "args": {"path": "/v/x"}, "cwd": "/v"}"#;
        let (req, _cwd) = providers::parse_tool_request(provider, json).unwrap();
        assert_eq!(req.agent, None, "{provider:?}");
    }
}

#[test]
fn omp_and_opencode_allow_body_is_the_context_and_deny_ignores_it() {
    for provider in [Provider::Omp, Provider::OpenCode] {
        let allow = providers::render_decision(provider, &GuardDecision::Allow, Some("ctx"));
        assert!(allow.exit_zero, "{provider:?}");
        assert_eq!(allow.body, "ctx", "{provider:?}");

        let none = providers::render_decision(provider, &GuardDecision::Allow, None);
        assert_eq!(none.body, "", "{provider:?}");

        let deny = providers::render_decision(
            provider,
            &GuardDecision::Deny {
                reason: "writable set: /v".to_owned(),
            },
            Some("ctx"),
        );
        assert!(!deny.exit_zero, "{provider:?}");
        assert_eq!(deny.body, "writable set: /v", "{provider:?}");

        let slice = providers::render_context(provider, Some("ctx"));
        assert!(slice.exit_zero, "{provider:?}");
        assert_eq!(slice.body, "ctx", "{provider:?}");
    }
}

#[test]
fn t3_cannot_resume_or_take_a_prompt() {
    let t3 = providers::launch_contract(Provider::T3);
    assert_eq!(t3.binary, "t3");
    assert!(!t3.capabilities.supports_resume);
    assert!(!t3.capabilities.initial_prompt);
    assert!(!t3.capabilities.interactive);
    assert_eq!(
        providers::start_command(Provider::T3, true, &[])
            .unwrap_err()
            .code,
        "harness.no_resume"
    );
    assert_eq!(
        providers::start_command(Provider::T3, false, &[])
            .unwrap_err()
            .code,
        "harness.host_launched"
    );
    assert_eq!(
        providers::initial_prompt_args(Provider::T3, false, "x")
            .unwrap_err()
            .code,
        "harness.no_initial_prompt"
    );
}

#[test]
fn t3_renders_mcp_projections_and_guard_input_like_claude_code() {
    assert_eq!(
        providers::mcp_root_key(Provider::T3),
        providers::mcp_root_key(Provider::ClaudeCode)
    );
    assert_eq!(
        providers::session_projections(Provider::T3),
        providers::session_projections(Provider::ClaudeCode)
    );
    assert_eq!(
        providers::managed_artifacts(Provider::T3),
        providers::managed_artifacts(Provider::ClaudeCode)
    );
}

#[path = "mod/search_pattern.rs"]
mod search_pattern;
