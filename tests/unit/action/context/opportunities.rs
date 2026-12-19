use super::{Evidence, summarize};

#[test]
fn partial_history_never_yields_a_rate() {
    let mut e = Evidence {
        complete: true,
        exposed: true,
        eligible: 2,
        selected: 1,
        missing_reason: None,
    };
    assert_eq!(summarize(&e).rate, Some(0.5));
    e.complete = false;
    assert_eq!(summarize(&e).rate, None);
    assert_eq!(summarize(&e).status, "unknown");
}

#[test]
fn unknown_history_has_no_metrics() {
    let e = Evidence {
        complete: false,
        exposed: false,
        eligible: 0,
        selected: 0,
        missing_reason: Some("no session-to-packet link".to_owned()),
    };
    let summary = summarize(&e);
    assert_eq!(summary.status, "unknown");
    assert!(summary.eligible.is_none());
    assert!(summary.selected.is_none());
    assert!(summary.missed.is_none());
    assert!(summary.rate.is_none());
}

#[test]
fn complete_zero_demand_and_absence_are_distinct() {
    let base = Evidence {
        complete: true,
        exposed: true,
        eligible: 0,
        selected: 0,
        missing_reason: None,
    };
    assert_eq!(summarize(&base).status, "no_demand");
    let absent = Evidence {
        exposed: false,
        ..base
    };
    assert_eq!(summarize(&absent).status, "no_exposure");
}
