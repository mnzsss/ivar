use super::*;
use crate::domain::provider::T3ThreadId;

fn thread(id: &str) -> T3ThreadId {
    T3ThreadId::new(id).unwrap()
}

/// An active run whose last coordinator attached from `recorded`.
fn run_from(recorded: Option<&str>) -> RunReceipt {
    let mut receipt = started();
    receipt
        .resume(
            session("01"),
            Provider::ClaudeCode,
            recorded.map(thread),
            "T1",
        )
        .unwrap();
    receipt
}

#[test]
fn another_thread_conflicts_with_the_one_driving_an_active_run() {
    let receipt = run_from(Some("a"));

    assert_eq!(
        receipt.coordinated_elsewhere(Some(&thread("b"))),
        Some(&thread("a"))
    );
    assert_eq!(receipt.coordinated_elsewhere(Some(&thread("a"))), None);
}

#[test]
fn a_missing_thread_id_on_either_side_proves_no_conflict() {
    assert_eq!(run_from(Some("a")).coordinated_elsewhere(None), None);
    assert_eq!(
        run_from(None).coordinated_elsewhere(Some(&thread("b"))),
        None
    );
}

#[test]
fn a_run_that_is_not_active_has_no_thread_conflict() {
    let mut receipt = run_from(Some("a"));
    receipt
        .block(report(), diff(), session("01"), Provider::ClaudeCode, "T2")
        .unwrap();

    assert_eq!(receipt.coordinated_elsewhere(Some(&thread("b"))), None);
}

#[test]
fn a_coordinator_thread_round_trips_and_is_left_out_when_absent() {
    for recorded in [Some("a"), None] {
        let receipt = run_from(recorded);

        let value = serde_json::to_value(&receipt).unwrap();

        assert_eq!(
            value["coordinators"][1].get("t3_thread"),
            recorded.map(|id| serde_json::json!(id)).as_ref()
        );
        assert_eq!(
            serde_json::from_value::<RunReceipt>(value).unwrap(),
            receipt
        );
    }
}
