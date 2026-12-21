#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;

use super::*;
use crate::domain::workflow::Runner;
use crate::error::Failure;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::test_support::utf8_temp_dir;

const T0: u64 = 1_000_000;

fn hall() -> (tempfile::TempDir, Layout) {
    let (dir, root) = utf8_temp_dir();
    (dir, Layout::at(root))
}

fn candidate(index: usize, instance: &str, model: &str) -> Candidate {
    Candidate {
        index,
        provider: instance.to_owned(),
        model: model.to_owned(),
        instance: instance.to_owned(),
        runner: Runner::Harness,
    }
}

fn request(candidates: Vec<Candidate>) -> Request {
    Request {
        stage: "implementation".to_owned(),
        candidates,
        attempted: Vec::new(),
        cooldown_seconds: 300,
        writer: None,
    }
}

fn writer_request(run: &str) -> Request {
    Request {
        writer: Some(Writer {
            feature: "checkout".to_owned(),
            task: "01.md".to_owned(),
            run_id: run.to_owned(),
            plan_fingerprint: String::new(),
        }),
        ..request(vec![candidate(0, "codex", "sol")])
    }
}

fn attempted_request(only: Candidate) -> Request {
    Request {
        attempted: vec![only],
        ..request(Vec::new())
    }
}

fn chosen(selection: &Selection) -> (usize, String, bool) {
    match selection {
        Selection::Selected {
            index,
            token,
            probe,
            ..
        } => (*index, token.clone(), *probe),
        other => panic!("expected a selection, got {other:?}"),
    }
}

#[test]
fn an_instance_failure_skips_every_model_of_that_instance() {
    let mut st = State::default();
    let req = request(vec![
        candidate(0, "opencode", "a"),
        candidate(1, "opencode", "b"),
    ]);
    let (_, token, _) = chosen(&st.select(&req, T0));
    st.record(&token, Outcome::InstanceRateLimited, None, T0)
        .unwrap();

    assert_eq!(
        st.select(&req, T0 + 1),
        Selection::CoolingDown {
            retry_at: T0 + 300,
            skipped: vec![
                Skipped {
                    index: 0,
                    retry_at: T0 + 300
                },
                Skipped {
                    index: 1,
                    retry_at: T0 + 300
                },
            ],
        }
    );
}

#[test]
fn a_model_failure_leaves_the_other_models_of_the_instance_eligible() {
    let mut st = State::default();
    let req = request(vec![candidate(0, "codex", "a"), candidate(1, "codex", "b")]);
    let (_, token, _) = chosen(&st.select(&req, T0));
    let (recorded, _) = st
        .record(&token, Outcome::ModelUnavailable, None, T0)
        .unwrap();
    assert_eq!(recorded.scope, Some(ScopeKind::Model));

    let (index, _, probe) = chosen(&st.select(&req, T0 + 1));
    assert_eq!((index, probe), (1, false));
}

#[test]
fn overlapping_instance_and_model_cooldowns_wait_for_the_later_one() {
    let mut st = State::default();
    let one = request(vec![candidate(0, "codex", "a")]);
    let (_, model_token, _) = chosen(&st.select(&one, T0));
    st.record(&model_token, Outcome::ModelUnavailable, Some(T0 + 900), T0)
        .unwrap();
    let other = request(vec![candidate(0, "codex", "b")]);
    let (_, instance_token, _) = chosen(&st.select(&other, T0));
    st.record(&instance_token, Outcome::InstanceRateLimited, None, T0)
        .unwrap();

    let Selection::CoolingDown { retry_at, .. } = st.select(&one, T0 + 301) else {
        panic!("the model cooldown still holds");
    };
    assert_eq!(retry_at, T0 + 900);
}

#[test]
fn a_greater_retry_time_is_accepted_and_a_smaller_one_is_not() {
    let mut st = State::default();
    let req = request(vec![candidate(0, "codex", "a")]);
    let (_, first, _) = chosen(&st.select(&req, T0));
    let (long, _) = st
        .record(&first, Outcome::InstanceRateLimited, Some(T0 + 5_000), T0)
        .unwrap();
    assert_eq!(long.retry_at, Some(T0 + 5_000));

    let (_, again, probe) = chosen(&st.select(&req, T0 + 5_000));
    assert!(probe);
    let (short, _) = st
        .record(
            &again,
            Outcome::InstanceRateLimited,
            Some(T0 + 10),
            T0 + 5_000,
        )
        .unwrap();
    assert_eq!(short.retry_at, Some(T0 + 5_300));
}

#[test]
fn a_retry_time_is_capped() {
    let mut st = State::default();
    let req = request(vec![candidate(0, "codex", "a")]);
    let (_, token, _) = chosen(&st.select(&req, T0));
    let (rec, _) = st
        .record(&token, Outcome::InstanceRateLimited, Some(u64::MAX), T0)
        .unwrap();
    assert_eq!(rec.retry_at, Some(T0 + MAX_RETRY_SECONDS));
}

#[test]
fn only_one_caller_gets_the_probe_after_a_cooldown() {
    let (_dir, layout) = hall();
    let layout = Arc::new(layout);
    let req = request(vec![candidate(0, "codex", "a")]);
    let (_, token, _) =
        transact_at(&layout, T0, |st, now| Ok(chosen(&st.select(&req, now)))).unwrap();
    transact_at(&layout, T0, |st, now| {
        st.record(&token, Outcome::InstanceRateLimited, None, now)
            .map_err(|_| unreachable!())
    })
    .unwrap();

    let results: Vec<Selection> = (0..8)
        .map(|_| {
            let layout = Arc::clone(&layout);
            let req = req.clone();
            std::thread::spawn(move || {
                transact_at(&layout, T0 + 301, |st, now| Ok(st.select(&req, now))).unwrap()
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .collect();

    let probes = results
        .iter()
        .filter(|s| matches!(s, Selection::Selected { .. }))
        .count();
    let cooling = results
        .iter()
        .filter(|s| matches!(s, Selection::CoolingDown { .. }))
        .count();
    assert_eq!((probes, cooling), (1, 7));
}

#[test]
fn only_one_caller_holds_a_writer_key() {
    let (_dir, layout) = hall();
    let layout = Arc::new(layout);
    let results: Vec<Selection> = (0..8)
        .map(|n| {
            let layout = Arc::clone(&layout);
            std::thread::spawn(move || {
                let req = writer_request(&format!("run-{n}"));
                transact_at(&layout, T0, |st, now| Ok(st.select(&req, now))).unwrap()
            })
        })
        .collect::<Vec<_>>()
        .into_iter()
        .map(|handle| handle.join().unwrap())
        .collect();

    let held = results
        .iter()
        .filter(|s| matches!(s, Selection::Selected { .. }))
        .count();
    let busy = results
        .iter()
        .filter(|s| matches!(s, Selection::WriterBusy { .. }))
        .count();
    assert_eq!((held, busy), (1, 7));
}

#[test]
fn an_orphaned_probe_expires_and_the_cooldown_can_be_probed_again() {
    let mut st = State::default();
    let req = request(vec![candidate(0, "codex", "a")]);
    let (_, token, _) = chosen(&st.select(&req, T0));
    st.record(&token, Outcome::InstanceRateLimited, None, T0)
        .unwrap();

    let (_, lost, probe) = chosen(&st.select(&req, T0 + 300));
    assert!(probe);
    let Selection::CoolingDown { retry_at, .. } = st.select(&req, T0 + 301) else {
        panic!("a live probe holds the cooldown");
    };
    assert_eq!(retry_at, T0 + 300 + PROBE_SECONDS);

    let (_, next, probe) = chosen(&st.select(&req, T0 + 300 + PROBE_SECONDS));
    assert!(probe);
    // The lost probe answers late: it cannot clear what the new one owns.
    st.record(&lost, Outcome::Succeeded, None, T0 + 1_000)
        .unwrap();
    assert!(matches!(
        st.select(&req, T0 + 1_001),
        Selection::CoolingDown { .. }
    ));
    st.record(&next, Outcome::Succeeded, None, T0 + 1_002)
        .unwrap();
    assert!(!chosen(&st.select(&req, T0 + 1_003)).2);
}

#[test]
fn a_stale_success_does_not_clear_a_newer_failure() {
    let mut st = State::default();
    let req = request(vec![candidate(0, "codex", "a")]);
    let (_, first, _) = chosen(&st.select(&req, T0));
    let (_, racer, _) = chosen(&st.select(&req, T0));
    st.record(&first, Outcome::InstanceRateLimited, None, T0)
        .unwrap();
    let (_, probe_token, _) = chosen(&st.select(&req, T0 + 300));
    // A second failure lands while the probe is out.
    st.record(&racer, Outcome::InstanceRateLimited, None, T0 + 310)
        .unwrap();
    st.record(&probe_token, Outcome::Succeeded, None, T0 + 320)
        .unwrap();

    let Selection::CoolingDown { retry_at, .. } = st.select(&req, T0 + 321) else {
        panic!("the newer cooldown survives an older success");
    };
    assert_eq!(retry_at, T0 + 610);
}

#[test]
fn a_success_clears_the_cooldown_its_probe_claimed() {
    let mut st = State::default();
    let req = request(vec![candidate(0, "codex", "a")]);
    let (_, first, _) = chosen(&st.select(&req, T0));
    st.record(&first, Outcome::InstanceRateLimited, None, T0)
        .unwrap();
    let (_, probe, _) = chosen(&st.select(&req, T0 + 300));
    st.record(&probe, Outcome::Succeeded, None, T0 + 310)
        .unwrap();
    assert!(!chosen(&st.select(&req, T0 + 311)).2);
}

#[test]
fn reporting_twice_returns_the_first_result_and_changes_nothing() {
    let mut st = State::default();
    let req = request(vec![candidate(0, "codex", "a")]);
    let (_, token, _) = chosen(&st.select(&req, T0));
    let (first, repeated) = st
        .record(&token, Outcome::InstanceRateLimited, None, T0)
        .unwrap();
    assert!(!repeated);
    let (second, repeated) = st
        .record(&token, Outcome::Succeeded, None, T0 + 100)
        .unwrap();
    assert!(repeated);
    assert_eq!(first, second);
    assert!(matches!(
        st.select(&req, T0 + 101),
        Selection::CoolingDown { .. }
    ));
}

#[test]
fn an_unknown_token_is_refused() {
    assert_eq!(
        State::default().record("wf_nope", Outcome::Succeeded, None, T0),
        Err(RecordError::UnknownAttempt)
    );
}

#[test]
fn a_pending_writer_survives_pruning_and_only_its_record_frees_the_key() {
    let mut st = State::default();
    let (_, token, _) = chosen(&st.select(&writer_request("run-a"), T0));
    let much_later = T0 + 30 * 24 * 60 * 60;
    st.prune(much_later);
    assert_eq!(
        st.select(&writer_request("run-b"), much_later),
        Selection::WriterBusy {
            token: token.clone(),
            run_id: "run-a".to_owned()
        }
    );

    st.record(&token, Outcome::Cancelled, None, much_later)
        .unwrap();
    chosen(&st.select(&writer_request("run-b"), much_later));
}

#[test]
fn a_writer_is_released_in_the_same_step_that_starts_the_cooldown() {
    let mut st = State::default();
    let (_, token, _) = chosen(&st.select(&writer_request("run-a"), T0));
    st.record(&token, Outcome::InstanceRateLimited, None, T0)
        .unwrap();
    assert!(matches!(
        st.select(&writer_request("run-b"), T0 + 1),
        Selection::CoolingDown { .. }
    ));
}

#[test]
fn finished_attempts_and_stale_cooldowns_are_pruned() {
    let mut st = State::default();
    let req = request(vec![candidate(0, "codex", "a")]);
    let (_, token, _) = chosen(&st.select(&req, T0));
    st.record(&token, Outcome::InstanceRateLimited, None, T0)
        .unwrap();
    st.prune(T0 + 8 * 24 * 60 * 60);
    assert!(st.attempt(&token).is_none());
    assert!(!chosen(&st.select(&req, T0 + 8 * 24 * 60 * 60)).2);
}

/// The cap keeps the most recently completed attempts, not the earliest
/// selected: a writer that was long-running and finishes after the cap is full
/// is still answerable on a repeated report.
#[test]
fn the_finished_cap_evicts_by_completion_time_and_keeps_the_current_one() {
    let mut st = State::default();
    let req = request(vec![candidate(0, "codex", "a")]);
    let (_, slow, _) = chosen(&st.select(&req, T0));
    for i in 0..(MAX_FINISHED as u64 + 4) {
        let (_, token, _) = chosen(&st.select(&req, T0 + 1 + i));
        st.record(&token, Outcome::Succeeded, None, T0 + 1 + i)
            .unwrap();
        st.prune(T0 + 1 + i);
    }
    let done = T0 + 1_000;
    let (first, _) = st.record(&slow, Outcome::Succeeded, None, done).unwrap();
    st.prune(done);
    let (again, repeated) = st
        .record(&slow, Outcome::TaskFailed, None, done + 1)
        .unwrap();
    assert!(repeated);
    assert_eq!(first, again);
    let finished = st.attempts.iter().filter(|a| a.finished.is_some()).count();
    assert_eq!(finished, MAX_FINISHED);
}

#[test]
fn an_unreadable_state_is_reported_and_left_in_place() {
    let (_dir, layout) = hall();
    fs::ensure_dir(&layout.workflow_state_dir()).unwrap();
    let path = layout.workflow_state_dir().join("state.json");
    fs::write_text(&path, "{ not json").unwrap();

    let failure = transact_at(&layout, T0, |_, _| Ok(())).unwrap_err();
    assert_eq!(failure.code, "workflow.state_unreadable");
    // A reset drops more than cooldowns: the message must say what, and ask
    // for a check that no writer child is live.
    let advice = &failure.fix_actions.first().unwrap().what;
    for needed in ["open attempts", "writer reservations", "no writer child"] {
        assert!(advice.contains(needed), "`{needed}` missing from: {advice}");
    }
    assert_eq!(fs::read_text(&path).unwrap().as_deref(), Some("{ not json"));
}

#[test]
fn a_state_of_another_version_is_reported_and_left_in_place() {
    let (_dir, layout) = hall();
    fs::ensure_dir(&layout.workflow_state_dir()).unwrap();
    let path = layout.workflow_state_dir().join("state.json");
    let future = r#"{"version":9,"seq":0}"#;
    fs::write_text(&path, future).unwrap();

    assert!(transact_at(&layout, T0, |_, _| Ok(())).is_err());
    assert_eq!(fs::read_text(&path).unwrap().as_deref(), Some(future));
}

#[test]
fn a_failed_transaction_writes_nothing() {
    let (_dir, layout) = hall();
    let req = request(vec![candidate(0, "codex", "a")]);
    let result: Result<(), Failure> = transact_at(&layout, T0, |st, now| {
        st.select(&req, now);
        Err(Failure::blocked("test.refused", "refused"))
    });
    assert!(result.is_err());
    assert!(!layout.workflow_state_dir().join("state.json").exists());
}

#[test]
fn the_state_never_travels_in_a_feature_snapshot() {
    let (_dir, layout) = hall();
    let state_dir = layout.workflow_state_dir();
    assert!(!state_dir.starts_with(layout.features_dir()));
    for portable in crate::store::layout::PORTABLE_PATHS {
        assert!(
            !portable.starts_with("workflow") && !portable.contains("state.json"),
            "`{portable}` would carry routing state between machines"
        );
    }
}

#[test]
fn the_state_holds_outcomes_and_no_raw_failure_text() {
    let (_dir, layout) = hall();
    let req = request(vec![candidate(0, "codex", "a")]);
    let (_, token, _) =
        transact_at(&layout, T0, |st, now| Ok(chosen(&st.select(&req, now)))).unwrap();
    transact_at(&layout, T0, |st, now| {
        st.record(&token, Outcome::InstanceRateLimited, None, now)
            .map_err(|_| unreachable!())
    })
    .unwrap();
    let text = fs::read_text(&layout.workflow_state_dir().join("state.json"))
        .unwrap()
        .unwrap();
    assert!(text.contains("instance_rate_limited"));
    assert!(!text.contains("error_items"));
}

#[test]
fn an_attempted_candidate_that_is_cooling_reports_the_cooldown_not_unavailable() {
    let mut st = State::default();
    let only = candidate(0, "codex", "a");
    let (_, token, _) = chosen(&st.select(&request(vec![only.clone()]), T0));
    st.record(&token, Outcome::InstanceRateLimited, None, T0)
        .unwrap();

    let Selection::CoolingDown { retry_at, .. } =
        st.select(&attempted_request(only.clone()), T0 + 1)
    else {
        panic!("the only candidate is attempted and cooling down");
    };
    assert_eq!(retry_at, T0 + 300);
    // Once the cooldown ends an attempted candidate is still not selectable.
    assert_eq!(
        st.select(&attempted_request(only), T0 + 301),
        Selection::Unavailable
    );
}

#[test]
fn a_busy_writer_names_its_holder() {
    let mut st = State::default();
    let (_, token, _) = chosen(&st.select(&writer_request("run-a"), T0));
    assert_eq!(
        st.select(&writer_request("run-b"), T0 + 1),
        Selection::WriterBusy {
            token: token.clone(),
            run_id: "run-a".to_owned()
        }
    );
    st.record(&token, Outcome::Cancelled, None, T0 + 2).unwrap();
    chosen(&st.select(&writer_request("run-b"), T0 + 3));
}

#[test]
fn a_fresh_attempted_list_after_the_cooldown_probes_the_candidate() {
    let mut st = State::default();
    let only = candidate(0, "codex", "a");
    let (_, token, _) = chosen(&st.select(&request(vec![only.clone()]), T0));
    st.record(&token, Outcome::InstanceRateLimited, None, T0)
        .unwrap();

    // The chain that hit the rate limit pauses on the cooldown.
    let Selection::CoolingDown { retry_at, .. } =
        st.select(&attempted_request(only.clone()), T0 + 1)
    else {
        panic!("the only candidate is attempted and cooling down");
    };
    assert_eq!(retry_at, T0 + 300);

    // A resumed run starts a new chain with an empty `attempted`: the cooled
    // candidate is selectable again, as the probe.
    let (index, _, probe) = chosen(&st.select(&request(vec![only]), retry_at));
    assert_eq!(index, 0);
    assert!(probe, "the first try after the cooldown is the probe");
}
