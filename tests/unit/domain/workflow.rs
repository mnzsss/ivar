#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;

fn policy(json: &str) -> WorkflowPolicy {
    serde_json::from_str(json).unwrap()
}

fn target(provider: &str, model: &str) -> ModelTarget {
    ModelTarget {
        provider: provider.to_owned(),
        model: model.to_owned(),
        reasoning_effort: None,
        runner: None,
    }
}

#[test]
fn no_layer_inherits_every_stage_and_uses_the_default_cooldown() {
    let resolved = resolve_workflow(None, None, None).unwrap();
    for role in [
        &resolved.roles.plan,
        &resolved.roles.implementation,
        &resolved.roles.code_review,
    ] {
        assert_eq!(role.source, Source::Inherit);
        assert!(role.targets.is_empty());
        assert_eq!(role.fallback_cooldown_seconds, DEFAULT_COOLDOWN_SECONDS);
    }
}

#[test]
fn each_stage_takes_its_whole_list_from_the_highest_layer_that_declares_it() {
    let hall = policy(
        r#"{"models":{
        "plan":[{"provider":"claude-code","model":"opus"}],
        "implementation":[{"provider":"claude-code","model":"sonnet"},{"provider":"codex","model":"sol"}]}}"#,
    );
    let local =
        policy(r#"{"models":{"implementation":[{"provider":"opencode","model":"deepseek"}]}}"#);
    let run = policy(r#"{"models":{"code_review":[{"provider":"codex","model":"sol"}]}}"#);
    let resolved = resolve_workflow(Some(&hall), Some(&local), Some(&run)).unwrap();
    assert_eq!(resolved.roles.plan.source, Source::Hall);
    assert_eq!(resolved.roles.implementation.source, Source::Local);
    assert_eq!(
        resolved.roles.implementation.targets,
        vec![target("opencode", "deepseek")]
    );
    assert_eq!(resolved.roles.code_review.source, Source::Override);
}

#[test]
fn a_two_target_chain_keeps_its_order() {
    let hall = policy(
        r#"{"models":{"implementation":[
        {"provider":"claude-code","model":"sonnet"},
        {"provider":"codex","model":"sol","reasoning_effort":"xhigh"}]}}"#,
    );
    let resolved = resolve_workflow(Some(&hall), None, None).unwrap();
    let targets = &resolved.roles.implementation.targets;
    assert_eq!(targets[0].provider, "claude-code");
    assert_eq!(targets[1].reasoning_effort.as_deref(), Some("xhigh"));
}

#[test]
fn the_cooldown_resolves_on_its_own_over_the_same_layers() {
    let hall = policy(r#"{"fallback_cooldown_seconds":600}"#);
    let local = policy(r#"{"fallback_cooldown_seconds":60}"#);
    assert_eq!(
        resolve_workflow(Some(&hall), None, None)
            .unwrap()
            .fallback_cooldown_seconds,
        600
    );
    let resolved = resolve_workflow(Some(&hall), Some(&local), None).unwrap();
    assert_eq!(resolved.fallback_cooldown_seconds, 60);
    assert_eq!(resolved.roles.plan.fallback_cooldown_seconds, 60);
}

#[test]
fn a_zero_cooldown_an_empty_chain_and_blank_fields_are_refused() {
    for json in [
        r#"{"fallback_cooldown_seconds":0}"#,
        r#"{"models":{"plan":[]}}"#,
        r#"{"models":{"plan":[{"provider":" ","model":"opus"}]}}"#,
        r#"{"models":{"plan":[{"provider":"codex","model":""}]}}"#,
        r#"{"models":{"plan":[{"provider":"codex","model":"sol","reasoning_effort":""}]}}"#,
        r#"{"models":{"plan":[{"provider":"gemini","model":"pro"}]}}"#,
    ] {
        assert!(policy(json).validate().is_err(), "{json}");
    }
}

#[test]
fn unknown_keys_and_unknown_runners_do_not_parse() {
    for json in [
        r#"{"models":{"review":[{"provider":"codex","model":"sol"}]}}"#,
        r#"{"models":{"plan":[{"provider":"codex","model":"sol","effort":"high"}]}}"#,
        r#"{"models":{"plan":[{"provider":"codex","model":"sol","runner":"docker"}]}}"#,
        r#"{"cooldown":5}"#,
    ] {
        assert!(
            serde_json::from_str::<WorkflowPolicy>(json).is_err(),
            "{json}"
        );
    }
}

#[test]
fn codex_cli_runs_codex_in_code_review_only_and_never_twice() {
    let ok = policy(
        r#"{"models":{"code_review":[{"provider":"codex","model":"sol"},
        {"provider":"codex","model":"sol","runner":"codex-cli"}]}}"#,
    );
    ok.validate().unwrap();
    for json in [
        r#"{"models":{"implementation":[{"provider":"codex","model":"sol","runner":"codex-cli"}]}}"#,
        r#"{"models":{"code_review":[{"provider":"claude-code","model":"opus","runner":"codex-cli"}]}}"#,
        r#"{"models":{"code_review":[{"provider":"codex","model":"sol","runner":"codex-cli"},{"provider":"codex","model":"sol","runner":"codex-cli"}]}}"#,
        r#"{"models":{"code_review":[{"provider":"codex","model":"sol"},{"provider":"codex","model":"sol","runner":"harness"}]}}"#,
    ] {
        assert!(policy(json).validate().is_err(), "{json}");
    }
}

#[test]
fn a_provider_must_be_registered() {
    let hall = policy(r#"{"models":{"plan":[{"provider":"codex","model":"sol"}]}}"#);
    assert!(hall.check_registered(&[Provider::ClaudeCode]).is_err());
    assert!(
        hall.check_registered(&[Provider::ClaudeCode, Provider::Codex])
            .is_ok()
    );
}

#[test]
fn resolving_refuses_an_invalid_layer() {
    let bad = policy(r#"{"models":{"plan":[]}}"#);
    assert!(resolve_workflow(None, Some(&bad), None).is_err());
}

#[test]
fn an_empty_policy_serialises_to_nothing_and_a_resolved_target_omits_unset_fields() {
    assert_eq!(
        serde_json::to_string(&WorkflowPolicy::default()).unwrap(),
        "{}"
    );
    assert_eq!(
        serde_json::to_string(&target("codex", "sol")).unwrap(),
        r#"{"provider":"codex","model":"sol"}"#
    );
}
