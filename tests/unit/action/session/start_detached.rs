#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! Detached and discovery sessions.

use super::*;

// -- detached sessions -----------------------------------------------------

/// A detached session must not spawn a provider: the view dir and its
/// session record exist when `start` returns, and no PTY was opened.
#[test]
fn detached_start_creates_the_view_dir_without_launching_a_provider() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());

    let report = start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: None,
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap();
    assert!(report.is_clean());

    let outcome = &report.value;
    assert!(outcome.detached);
    assert!(fs::is_dir(&outcome.view_dir).unwrap());
    assert!(fs::is_dir(&outcome.view_dir.join("api")).unwrap());
    let state = SessionState::read(&outcome.view_dir).unwrap().unwrap();
    assert_eq!(state.provider(), Provider::ClaudeCode);
    assert_eq!(state.feature().unwrap().as_str(), "checkout");
    assert!(state.feature_bound_at().is_some());
}

#[test]
fn detached_start_reports_enforced_launch_command() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root);

    let report = start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: Some("claude-code".to_owned()),
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap();

    let outcome = report.value;
    assert!(outcome.detached);
    let expected_cmd = format!(
        "ivar session sandbox --session {} -- claude",
        outcome.session_id
    );
    assert_eq!(
        outcome.launch_command.as_deref(),
        Some(expected_cmd.as_str())
    );

    let mut buf = Vec::new();
    outcome.write_human(&mut buf).unwrap();
    let human_output = String::from_utf8(buf).unwrap();
    assert!(human_output.contains("To launch provider under write guard:"));
    assert!(human_output.contains(&expected_cmd));
}

#[test]
fn a_detached_resume_reports_a_launch_command_that_resumes() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root);

    let report = start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: true,
            provider: Some("claude-code".to_owned()),
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap();

    let outcome = report.value;
    let expected_cmd = format!(
        "ivar session sandbox --session {} --resume -- claude",
        outcome.session_id
    );
    assert_eq!(
        outcome.launch_command.as_deref(),
        Some(expected_cmd.as_str())
    );
}

/// `R-PROMPT-DETACHED` and `R-PROMPT-EPHEMERAL`: the printed launch carries
/// the prompt shell-quoted, and the session record never holds it.
#[test]
fn a_detached_start_with_a_prompt_quotes_it_and_keeps_no_record_of_it() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root);
    let prompt = "Use the ivar-execute-approved-plan skill on `checkout`; don't stop at $HOME";

    let outcome = start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: Some("claude-code".to_owned()),
            detached: true,
            relay: false,
            prompt: Some(prompt.to_owned()),
            profile: None,
            capture: false,
        },
    )
    .unwrap()
    .value;

    let expected = format!(
        r"ivar session sandbox --session {} --prompt='Use the ivar-execute-approved-plan skill on `checkout`; don'\''t stop at $HOME' -- claude",
        outcome.session_id
    );
    assert_eq!(outcome.launch_command.as_deref(), Some(expected.as_str()));
    let record = std::fs::read_to_string(outcome.view_dir.join("state.json")).unwrap();
    assert!(
        !record.contains("ivar-execute-approved-plan"),
        "the prompt is never persisted: {record}"
    );
}

/// `R-PROMPT-RESUME`: a prompted resume on OpenCode is refused before any
/// view dir exists.
#[test]
fn a_prompted_resume_on_opencode_is_refused_before_the_view_dir() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());

    let failure = start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: true,
            provider: Some("opencode".to_owned()),
            detached: true,
            relay: false,
            prompt: Some("go".to_owned()),
            profile: None,
            capture: false,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "harness.no_resume_prompt");
    let sessions = root.join(".ivar/features/checkout/sessions");
    assert!(
        std::fs::read_dir(&sessions).map_or(true, |mut entries| entries.next().is_none()),
        "no view dir is created"
    );
}

#[test]
fn a_prompted_session_wraps_with_the_prompt_before_the_provider() {
    let session_id = SessionId::new("6f0c9d5f-0000-4000-8000-000000000000").unwrap();

    let wrapped = crate::action::session::start::wrap_with_sandbox(
        Provider::Omp,
        &session_id,
        false,
        Some("-go"),
    )
    .expect("wrapping with sandbox must succeed");

    assert_eq!(
        wrapped.arguments(),
        &[
            "session",
            "sandbox",
            "--session",
            "6f0c9d5f-0000-4000-8000-000000000000",
            "--prompt=-go",
            "--",
            "omp"
        ]
    );
}

/// Without a terminal there is nothing to hold the provider open, so a start
/// from a pipe or an agent's shell must leave a live, connectable session.
#[test]
fn start_without_a_tty_leaves_a_detached_session() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root);

    let report = start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: None,
            detached: false,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap();

    assert!(report.value.detached);
    let mut buf = Vec::new();
    report.value.write_human(&mut buf).unwrap();
    assert!(!String::from_utf8(buf).unwrap().contains("ended"));
}

/// A detached discovery session binds no feature, so a memory MCP server
/// started before it cannot tell which one a call belongs to: the start says so.
#[test]
fn a_detached_discovery_start_notices_that_memory_tools_are_unbound() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root);
    let input = |feature: Option<&str>| StartInput {
        feature: feature.map(str::to_owned),
        resume: false,
        provider: None,
        detached: true,
        relay: false,
        prompt: None,
        profile: None,
        capture: false,
    };

    let discovery = start(&ctx, input(None)).unwrap().value;
    let notice = discovery.memory_notice.as_deref().unwrap();
    assert!(notice.contains("`feature`"), "{notice}");
    assert!(
        notice.contains("ivar memory review <feature> --confirm"),
        "{notice}"
    );
    let mut human = Vec::new();
    discovery.write_human(&mut human).unwrap();
    assert!(
        String::from_utf8(human)
            .unwrap()
            .contains("Note: The memory MCP tools")
    );
    assert!(serde_json::to_value(&discovery).unwrap()["memory_notice"].is_string());

    let bound = start(&ctx, input(Some("checkout"))).unwrap().value;
    assert!(bound.memory_notice.is_none());
    assert!(
        serde_json::to_value(&bound)
            .unwrap()
            .get("memory_notice")
            .is_none()
    );
}

// -- discovery sessions ----------------------------------------------------

/// No feature named: the session materialises in the hall's own session
/// tree, its record binds nothing, and the promoted repo is linked to its
/// read-only default-branch worktree rather than the feature worktree.
#[test]
fn start_without_a_feature_creates_a_discovery_session() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());

    let report = start(
        &ctx,
        StartInput {
            feature: None,
            resume: false,
            provider: None,
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap();
    assert!(report.is_clean());

    let outcome = &report.value;
    assert!(outcome.feature.is_none());
    assert!(
        outcome
            .view_dir
            .as_str()
            .contains(&format!(".ivar/sessions/{}", outcome.session_id)),
        "the view dir must live in the hall session tree: {}",
        outcome.view_dir
    );
    assert!(fs::is_dir(&outcome.view_dir).unwrap());

    let target = read_link_target(&outcome.view_dir.join("api"));
    assert!(
        target.as_str().contains(".ivar/repos/api/main"),
        "a discovery session links the default worktree: {target}"
    );

    let state = SessionState::read(&outcome.view_dir).unwrap().unwrap();
    assert!(state.is_discovery());
    assert_eq!(state.feature_bound_at(), None);
    assert_eq!(state.provider(), Provider::ClaudeCode);
}

/// The two halves of the flow meet: `session convert` binds the session
/// `start` produced.
#[test]
fn a_started_discovery_session_can_be_converted() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());

    let started = start(
        &ctx,
        StartInput {
            feature: None,
            resume: false,
            provider: None,
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap()
    .value;

    // Create a discovery doc and record the session on it.
    crate::action::discovery::create::create(
        &ctx,
        crate::action::discovery::create::CreateInput {
            name: "checkout".to_owned(),
            title: None,
        },
    )
    .unwrap();
    crate::action::discovery::amend::amend(
        &ctx,
        crate::action::discovery::amend::AmendInput {
            name: "checkout".to_owned(),
            content: String::new(),
            merge: false,
            expected_hash: None,
            session_id: Some(started.session_id.clone()),
        },
    )
    .unwrap();

    let converted = conversion::convert(
        &ctx,
        &ConvertInput {
            session_id: started.session_id.clone(),
        },
    )
    .unwrap()
    .value;

    assert_eq!(converted.session_id, started.session_id);
    assert!(
        !fs::is_dir(&started.view_dir).unwrap(),
        "the discovery view dir moves into the feature tree"
    );
}

/// A relay hands one feature's work over; with no feature there is
/// nothing to hand over.
#[test]
fn relay_without_a_feature_is_blocked() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());

    let failure = start(
        &ctx,
        StartInput {
            feature: None,
            resume: false,
            provider: Some("opencode".to_owned()),
            detached: true,
            relay: true,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.relay_needs_feature");
}

// -- request capture -------------------------------------------------------

fn capture_input(provider: Option<&str>, capture: bool) -> StartInput {
    StartInput {
        feature: Some("checkout".to_owned()),
        resume: false,
        provider: provider.map(str::to_owned),
        detached: true,
        relay: false,
        prompt: None,
        profile: None,
        capture,
    }
}

#[test]
fn capture_on_an_unsupported_provider_fails_before_any_view_dir_exists() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let sessions = layout.feature_sessions_dir(&FeatureName::new("checkout").unwrap());
    for provider in ["opencode", "omp", "t3"] {
        let failure = start(&Ctx::new(root.clone()), capture_input(Some(provider), true))
            .expect_err(provider);
        assert_eq!(failure.code, "session.capture_unsupported", "{provider}");
        assert!(
            !sessions.exists() || std::fs::read_dir(&sessions).unwrap().next().is_none(),
            "{provider}"
        );
    }
    assert!(!layout.captures_dir().exists());
}

#[test]
fn a_detached_capture_start_records_the_request_and_starts_no_proxy() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let report = start(
        &Ctx::new(root.clone()),
        capture_input(Some("claude-code"), true),
    )
    .unwrap();
    let outcome = &report.value;
    assert_eq!(
        outcome.capture.as_ref().unwrap().directory,
        layout.captures_dir().join(&outcome.session_id)
    );
    let state = SessionState::read(&outcome.view_dir).unwrap().unwrap();
    assert!(state.capture_requested);
    // Nothing launched, so nothing was written under the capture root.
    assert!(!layout.captures_dir().join(&outcome.session_id).exists());
    let json = serde_json::to_value(outcome).unwrap();
    assert!(json["capture"]["directory"].is_string());
    let mut human = Vec::new();
    outcome.write_human(&mut human).unwrap();
    assert!(
        String::from_utf8(human)
            .unwrap()
            .contains("Request capture is on")
    );
}

#[test]
fn without_capture_the_record_and_the_outcome_say_nothing_about_it() {
    let (_guard, root) = hall_with_promoted_feature();
    let report = start(&Ctx::new(root), capture_input(Some("claude-code"), false)).unwrap();
    assert!(report.value.capture.is_none());
    let raw = std::fs::read_to_string(report.value.view_dir.join("state.json")).unwrap();
    assert!(!raw.contains("capture"), "{raw}");
    assert!(
        serde_json::to_value(&report.value)
            .unwrap()
            .get("capture")
            .is_none()
    );
}
