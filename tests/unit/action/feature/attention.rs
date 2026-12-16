#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
use super::*;

fn item(state: AttentionState, code: &str) -> AttentionItem {
    AttentionItem {
        code: code.to_owned(),
        state,
        owner: AttentionOwner::Coordinator,
        next_action: "act".to_owned(),
        feature: FeatureName::new("f").unwrap(),
        repo: None,
        observed_at: None,
        age_seconds: None,
    }
}

#[test]
fn state_priority_puts_failure_before_decision_before_clear() {
    assert!(AttentionState::Failed < AttentionState::NeedsHuman);
    assert!(AttentionState::NeedsHuman < AttentionState::Running);
    assert!(AttentionState::Running < AttentionState::Unknown);
    assert!(AttentionState::Unknown < AttentionState::Review);
    assert!(AttentionState::Review < AttentionState::Clear);
}

#[test]
fn human_output_names_action_owner_and_reason_then_the_rest() {
    let attention = Attention {
        primary: Some(item(AttentionState::Failed, "attention.run_failed")),
        items: vec![
            item(AttentionState::Failed, "attention.run_failed"),
            item(AttentionState::Review, "attention.comments_open"),
        ],
        suggestions: Vec::new(),
    };
    let mut out = Vec::new();
    attention.write_human(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("next: act"));
    assert!(text.contains("owner: coordinator; because the last run failed"));
    assert!(text.contains("also:"));
    assert!(text.contains("local review comments are still open"));
}

#[test]
fn age_is_never_negative() {
    let mut sink = Sink {
        now: 100,
        items: Vec::new(),
    };
    let f = FeatureName::new("f").unwrap();
    sink.push(
        0,
        Finding::new(
            (
                "attention.x",
                AttentionState::Review,
                AttentionOwner::Human,
                String::new(),
            ),
            &f,
        )
        .observed(Some("2026-01-01T00:00:00Z")),
    );
    assert_eq!(sink.items[0].item.age_seconds, Some(0));
}
