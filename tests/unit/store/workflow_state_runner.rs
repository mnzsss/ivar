#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::domain::workflow::Runner;

const T0: u64 = 1_000_000;

fn candidate(index: usize, instance: &str, runner: Runner) -> Candidate {
    Candidate {
        index,
        provider: "codex".to_owned(),
        model: "sol".to_owned(),
        instance: instance.to_owned(),
        runner,
    }
}

fn request(candidates: Vec<Candidate>) -> Request {
    Request {
        stage: "code_review".to_owned(),
        candidates,
        attempted: Vec::new(),
        cooldown_seconds: 300,
        writer: None,
    }
}

fn pick(st: &mut State, candidates: Vec<Candidate>) -> (usize, String) {
    match st.select(&request(candidates), T0) {
        Selection::Selected { index, token, .. } => (index, token),
        other => panic!("expected a selection, got {other:?}"),
    }
}

/// A T3 instance may be named `codex-cli`, the id the local runner also uses.
#[test]
fn a_cooled_t3_instance_does_not_block_the_local_cli_runner_of_the_same_name() {
    let mut st = State::default();
    let both = || {
        vec![
            candidate(0, "codex-cli", Runner::Harness),
            candidate(1, "codex-cli", Runner::CodexCli),
        ]
    };
    let (index, token) = pick(&mut st, both());
    assert_eq!(index, 0);
    st.record(&token, Outcome::InstanceRateLimited, None, T0)
        .unwrap();
    let (index, _) = pick(&mut st, both());
    assert_eq!(index, 1);
}

#[test]
fn a_cooled_local_cli_runner_does_not_block_a_t3_instance_of_the_same_name() {
    let mut st = State::default();
    let (index, token) = pick(&mut st, vec![candidate(0, "codex-cli", Runner::CodexCli)]);
    assert_eq!(index, 0);
    st.record(&token, Outcome::InstanceUnavailable, None, T0)
        .unwrap();
    let (index, _) = pick(&mut st, vec![candidate(0, "codex-cli", Runner::Harness)]);
    assert_eq!(index, 0);
}

#[test]
fn a_cooldown_written_before_runners_were_scoped_still_reads() {
    let old = r#"{"version":1,"seq":1,"cooldowns":[{"scope":{"provider":"codex","instance":"codex"},
        "until":1000300,"generation":1}],"attempts":[]}"#;
    let mut st: State = serde_json::from_str(old).unwrap();
    // An entry with no runner is the harness's, which is where it came from.
    let outcome = st.select(&request(vec![candidate(0, "codex", Runner::Harness)]), T0);
    assert!(
        matches!(outcome, Selection::CoolingDown { .. }),
        "{outcome:?}"
    );
}
