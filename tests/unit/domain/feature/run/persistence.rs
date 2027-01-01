use super::*;

// -- legacy import ----------------------------------------------------------

#[test]
fn an_imported_board_becomes_a_terminal_legacy_receipt() {
    let receipt = RunReceipt::from_legacy(
        run_id(),
        feature(),
        "plans/checkout/plan.md",
        RunStatus::Interrupted,
        None,
        legacy_evidence(),
        "T0",
    );

    assert_eq!(receipt.provenance, RunProvenance::LegacyImport);
    assert_eq!(receipt.status, RunStatus::Interrupted);
    assert!(!receipt.holds_lock());
    assert_eq!(receipt.terminated_at.as_deref(), Some("T0"));
    assert!(receipt.coordinators.is_empty());
    assert_eq!(receipt.baseline, RunBaseline::empty());
    assert_eq!(receipt.checkpoints[0].kind, CheckpointKind::LegacyImport);
    assert_eq!(receipt.checkpoints[0].session, None);
    assert_eq!(receipt.legacy.as_ref(), Some(&legacy_evidence()));
}

/// A completed board keeps its outcome — the import is not allowed to
/// downgrade a run that really did succeed.
#[test]
fn an_imported_completed_board_keeps_its_outcome() {
    let receipt = RunReceipt::from_legacy(
        run_id(),
        feature(),
        "plans/checkout/plan.md",
        RunStatus::Succeeded,
        Some(RunOutcome::Succeeded),
        legacy_evidence(),
        "T0",
    );

    assert_eq!(receipt.status, RunStatus::Succeeded);
    assert_eq!(receipt.outcome, Some(RunOutcome::Succeeded));
}

/// A board with no graph fingerprint leaves nothing to pin to, and an empty
/// string is the honest answer — an imported receipt is terminal, so nothing
/// will ever compare it.
#[test]
fn an_imported_board_without_a_fingerprint_pins_to_nothing() {
    let mut evidence = legacy_evidence();
    evidence.plan_fingerprint = None;

    let receipt = RunReceipt::from_legacy(
        run_id(),
        feature(),
        "plans/checkout/plan.md",
        RunStatus::Interrupted,
        None,
        evidence,
        "T0",
    );

    assert_eq!(receipt.plan_fingerprint, "");
}

/// Nothing in the active lifecycle may resurrect an imported run: it is
/// terminal, and every transition says so.
#[test]
fn an_imported_receipt_cannot_be_resumed() {
    let mut receipt = RunReceipt::from_legacy(
        run_id(),
        feature(),
        "plans/checkout/plan.md",
        RunStatus::Interrupted,
        None,
        legacy_evidence(),
        "T0",
    );

    assert_eq!(
        receipt
            .resume(session("01"), Provider::ClaudeCode, None, "T1")
            .unwrap_err(),
        RunTransition::AlreadyTerminal {
            status: RunStatus::Interrupted,
            operation: "resume",
        }
    );
}

// -- serialization ----------------------------------------------------------

/// The whole aggregate round-trips, including the optional halves that only
/// serialize when they hold something.
#[test]
fn a_receipt_round_trips_through_json() {
    let mut receipt = started();
    receipt
        .block(report(), diff(), session("01"), Provider::ClaudeCode, "T1")
        .unwrap();
    receipt
        .resume(session("02"), Provider::OpenCode, None, "T2")
        .unwrap();
    receipt
        .terminate(
            RunOutcome::Succeeded,
            report(),
            diff(),
            session("02"),
            Provider::OpenCode,
            "T3",
        )
        .unwrap();

    let text = serde_json::to_string(&receipt).unwrap();
    let read_back: RunReceipt = serde_json::from_str(&text).unwrap();

    assert_eq!(read_back, receipt);
}

/// `deny_unknown_fields` on the receipt itself: a key nobody wrote is a
/// hand-edit or a newer binary, and either way reading it as if it were
/// understood is worse than refusing.
#[test]
fn a_receipt_carrying_an_unknown_field_does_not_deserialize() {
    let mut value = serde_json::to_value(started()).unwrap();
    value
        .as_object_mut()
        .unwrap()
        .insert("native_session".to_owned(), serde_json::json!("abc"));

    assert!(serde_json::from_value::<RunReceipt>(value).is_err());
}

/// The persisted maps are ordered, so two reads of the same state render
/// identically — no diff noise from a hash map's iteration order.
#[test]
fn persisted_evidence_maps_are_ordered_by_key() {
    let mut repos = BTreeMap::new();
    for name in ["valhalla", "ivar", "orca"] {
        repos.insert(
            name.to_owned(),
            RepoDiff {
                head: "c0ffee".to_owned(),
                changes: BTreeMap::new(),
            },
        );
    }

    let text = serde_json::to_string(&RunDiff { repos }).unwrap();

    let ivar = text.find("ivar").unwrap();
    let orca = text.find("orca").unwrap();
    let valhalla = text.find("valhalla").unwrap();
    assert!(
        ivar < orca && orca < valhalla,
        "keys must serialize in order: {text}"
    );
}

/// Forward-compatible where it has to be: a receipt written before a list
/// existed still reads, because those fields carry `#[serde(default)]`.
#[test]
fn a_receipt_missing_its_defaulted_lists_still_reads() {
    let json = r#"{
        "version": 1,
        "id": "6f1d9e64-0d1a-4f2b-9a5c-2b7e1d4c8a33",
        "feature": "checkout",
        "provenance": "native",
        "status": "active",
        "plan_path": "plans/checkout/plan.md",
        "plan_fingerprint": "plan-fp-1",
        "started_at": "T0",
        "updated_at": "T0"
    }"#;

    let receipt: RunReceipt = serde_json::from_str(json).unwrap();

    assert!(receipt.coordinators.is_empty());
    assert!(receipt.checkpoints.is_empty());
    assert_eq!(receipt.baseline, RunBaseline::empty());
}
