use super::*;
use crate::domain::memory_page::Tier;

#[test]
fn user_text_never_becomes_fts_syntax() {
    assert_eq!(
        fts_expression("worktree teardown").as_deref(),
        Some("\"worktree\" OR \"teardown\"")
    );
    assert_eq!(
        fts_expression("AND NEAR( * \"quoted\"").as_deref(),
        Some("\"AND\" OR \"NEAR(\" OR \"*\" OR \"quoted\"")
    );
    assert_eq!(fts_expression("   "), None);
}

#[test]
fn a_quote_only_input_is_blank() {
    assert_eq!(fts_expression("\""), None);
}

#[test]
fn the_tier_tie_break_weight_is_bounded_and_ordered() {
    assert!(tier_tie_break_weight(Tier::Semantic) >= tier_tie_break_weight(Tier::Procedural));
    assert!(tier_tie_break_weight(Tier::Procedural) > tier_tie_break_weight(Tier::Episodic));
    for tier in [
        Tier::Semantic,
        Tier::Procedural,
        Tier::Episodic,
        Tier::Working,
    ] {
        assert!((0.8..=1.2).contains(&tier_tie_break_weight(tier)));
    }
}

#[test]
fn follow_ups_in_the_query_are_detected_from_normalised_terms() {
    let terms = |words: &[&str]| words.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
    for word in ["follow-ups", "follow-up", "followups", "follow"] {
        assert!(query_names_follow_ups(&terms(&["worktree", word])));
    }
    assert!(!query_names_follow_ups(&terms(&["worktree", "teardown"])));
    assert!(!query_names_follow_ups(&[]));
}

#[test]
fn the_follow_ups_prior_is_a_moderate_demotion() {
    let prior = std::hint::black_box(FOLLOW_UPS_PRIOR);
    assert!(prior > 0.0 && prior < 1.0);
    assert_eq!(FOLLOW_UPS_TAG, "follow-ups");
}
