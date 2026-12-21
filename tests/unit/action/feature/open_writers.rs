#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::domain::workflow::Runner;
use crate::error::Failure;
use crate::store::layout::Layout;
use crate::store::workflow_state::{Candidate, Request, Selection, Writer, transact};

/// Reserve the writer of `feature`'s `01-a` packet in the routing state, as a
/// `workflow select` for a writer would, and return its attempt token.
pub(crate) fn reserve_writer(layout: &Layout, feature: &str) -> String {
    transact(layout, |st, now| {
        let selection = st.select(
            &Request {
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
                    plan_fingerprint: "fp".to_owned(),
                }),
            },
            now,
        );
        let Selection::Selected { token, .. } = selection else {
            return Err(Failure::failed(
                "test.writer_not_reserved",
                format!("the writer was not reserved: {selection:?}"),
            ));
        };
        Ok(token)
    })
    .unwrap()
}

#[test]
fn no_open_writer_is_no_refusal() {
    let (_dir, root) = crate::test_support::utf8_temp_dir();
    let layout = Layout::at(root);
    let routing = crate::store::workflow_state::hold(&layout).unwrap();
    let name = crate::domain::name::FeatureName::new("checkout").unwrap();
    super::refuse_open_writers(&routing, [&name]).unwrap();
}
