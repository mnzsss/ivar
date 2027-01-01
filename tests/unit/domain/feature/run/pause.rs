use super::*;

// -- pause ------------------------------------------------------------------

/// A pause is a mid-wave stop: the run keeps its lock, lands on the status
/// `start --resume` re-attaches from, and says where it left off.
#[test]
fn pausing_blocks_the_run_and_records_the_summary_on_a_paused_checkpoint() {
    let mut receipt = started();

    receipt
        .pause(
            session("01"),
            Provider::ClaudeCode,
            "01 done; 02 pending; next: 02".to_owned(),
            "T1",
        )
        .unwrap();

    assert_eq!(receipt.status, RunStatus::Blocked);
    assert!(receipt.holds_lock());
    assert_eq!(receipt.updated_at, "T1");
    assert_eq!(receipt.outcome, None);
    let checkpoint = receipt.checkpoints.last().unwrap();
    assert_eq!(checkpoint.kind, CheckpointKind::Paused);
    assert_eq!(checkpoint.status, RunStatus::Blocked);
    assert_eq!(checkpoint.session, Some(session("01")));
    assert_eq!(
        checkpoint.summary.as_deref(),
        Some("01 done; 02 pending; next: 02")
    );
    assert_eq!(checkpoint.wave, None);
}

#[test]
fn a_paused_run_resumes() {
    let mut receipt = started();
    receipt
        .pause(session("01"), Provider::ClaudeCode, "stop".to_owned(), "T1")
        .unwrap();

    receipt
        .resume(session("02"), Provider::ClaudeCode, None, "T2")
        .unwrap();

    assert_eq!(receipt.status, RunStatus::Active);
    assert_eq!(
        receipt.checkpoints.last().unwrap().kind,
        CheckpointKind::Resumed
    );
}

#[test]
fn only_an_active_run_pauses() {
    let mut receipt = started();
    receipt
        .pause(session("01"), Provider::ClaudeCode, "stop".to_owned(), "T1")
        .unwrap();

    let refusal = receipt
        .pause(
            session("01"),
            Provider::ClaudeCode,
            "again".to_owned(),
            "T2",
        )
        .unwrap_err();

    assert_eq!(
        refusal,
        RunTransition::WrongState {
            status: RunStatus::Blocked,
            operation: "pause",
        }
    );
}

#[test]
fn a_paused_checkpoint_is_written_as_paused_and_reads_back() {
    let mut receipt = started();
    receipt
        .pause(session("01"), Provider::ClaudeCode, "stop".to_owned(), "T1")
        .unwrap();

    let text = serde_json::to_string(&receipt).unwrap();
    let back: RunReceipt = serde_json::from_str(&text).unwrap();

    assert!(text.contains(r#""kind":"paused""#), "{text}");
    assert!(text.contains(r#""summary":"stop""#), "{text}");
    assert_eq!(back, receipt);
    assert_eq!(CheckpointKind::Paused.to_string(), "paused");
    let started_only = serde_json::to_string(&started()).unwrap();
    assert!(!started_only.contains("summary"), "{started_only}");
}
