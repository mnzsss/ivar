//! Holding the routing state across a larger step, as a feature rename does.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use super::*;
use crate::store::layout::Layout;
use crate::test_support::utf8_temp_dir;

const T0: u64 = 1_000_000;

fn writer(feature: &str) -> Request {
    Request {
        stage: "implementation".to_owned(),
        candidates: vec![Candidate {
            index: 0,
            provider: "codex".to_owned(),
            model: "gpt-sol".to_owned(),
            instance: "codex".to_owned(),
            runner: Runner::Harness,
        }],
        attempted: Vec::new(),
        cooldown_seconds: 300,
        writer: Some(Writer {
            feature: feature.to_owned(),
            task: "01-a".to_owned(),
            run_id: "run-a".to_owned(),
            plan_fingerprint: String::new(),
        }),
    }
}

#[test]
fn a_held_state_keeps_a_reservation_out_until_it_is_released() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Arc::new(Layout::at(root));
    let held = hold(&layout).unwrap();
    assert!(held.open_writers("checkout").is_empty());

    let (done, finished) = mpsc::channel();
    let racer = {
        let layout = Arc::clone(&layout);
        std::thread::spawn(move || {
            transact_at(&layout, T0, |st, now| {
                Ok(st.select(&writer("checkout"), now))
            })
            .unwrap();
            done.send(()).unwrap();
        })
    };
    assert!(
        finished.recv_timeout(Duration::from_millis(300)).is_err(),
        "a reservation got in while the state was held"
    );
    drop(held);
    finished.recv_timeout(Duration::from_secs(10)).unwrap();
    racer.join().unwrap();
    assert_eq!(
        read(&layout, |st| st.open_writers("checkout").len()).unwrap(),
        1
    );
}

#[test]
fn a_held_state_sees_the_reservations_that_were_open() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    transact_at(&layout, T0, |st, now| {
        Ok(st.select(&writer("checkout"), now))
    })
    .unwrap();
    let held = hold(&layout).unwrap();
    assert_eq!(held.open_writers("checkout").len(), 1);
    assert!(held.open_writers("billing").is_empty());
}

/// A transaction that waits for the lock (a rename holds it through remote Git
/// operations) works at the time it got the lock, not the time it was asked:
/// a cooldown or probe expiry computed from the earlier time would already be
/// partly spent when the transaction ends.
#[test]
fn a_transaction_samples_the_clock_once_it_holds_the_lock() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Arc::new(Layout::at(root));
    let held = hold(&layout).unwrap();
    let asked_at = unix_now();

    let waiter = {
        let layout = Arc::clone(&layout);
        std::thread::spawn(move || transact(&layout, |_, now| Ok(now)).unwrap())
    };
    std::thread::sleep(Duration::from_millis(2100));
    drop(held);
    let worked_at = waiter.join().unwrap();
    assert!(
        worked_at >= asked_at + 2,
        "the transaction used {worked_at}, taken before the lock at {asked_at}"
    );
}
