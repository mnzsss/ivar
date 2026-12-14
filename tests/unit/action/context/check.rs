//! What a snapshot saved by an earlier ivar still matches.

use std::collections::BTreeMap;

use super::compare;
use crate::domain::context::{Record, TokenRange};
use crate::store::layout::Layout;

fn record(scope: &str, part: &str, hash: &str) -> Record {
    Record {
        id: "instruction:api/AGENTS.md".into(),
        part: part.into(),
        class: "instruction".into(),
        scope: scope.into(),
        hash: hash.into(),
        bytes: 1,
        tokens: TokenRange::ZERO,
        basis: "test".into(),
        counted: true,
    }
}

fn why(before: Record, now: Record) -> Vec<&'static str> {
    let layout = Layout::at(camino::Utf8PathBuf::from("/nowhere"));
    compare(&layout, &BTreeMap::new(), &[before], &[now])
        .iter()
        .map(|s| s.why)
        .collect()
}

#[test]
fn a_repo_instruction_file_recorded_whole_is_compared_with_its_body() {
    let now = record("repo:api", "body", "one");

    assert!(why(record("repo:api", "whole", "one"), now.clone()).is_empty());
    assert_eq!(why(record("repo:api", "whole", "two"), now), ["changed"]);
    // Only repo instruction files changed part.
    assert_eq!(
        why(
            record("hall", "whole", "one"),
            record("hall", "body", "one")
        ),
        ["removed"]
    );
}
