//! What a snapshot saved by an earlier ivar still matches.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use super::{CheckInput, compare, run};
use crate::action::Ctx;
use crate::action::context::diff::{self, DiffInput};
use crate::domain::context::{Record, TokenRange};
use crate::store::layout::Layout;
use crate::store::memory::db::MemoryDb;
use crate::test_support::seeded_hall;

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

#[test]
fn an_outdated_store_is_named_with_the_command_that_migrates_it() {
    let (_g, root) = seeded_hall();
    let path = Layout::at(root.clone()).memory_db();
    drop(MemoryDb::open(path.as_std_path()).unwrap());
    rusqlite::Connection::open(path.as_std_path())
        .unwrap()
        .execute_batch("UPDATE memory_schema SET version = 1;")
        .unwrap();
    let ctx = Ctx::new(root);

    let checked = run(
        &ctx,
        &CheckInput {
            task: "checkout/01-thing".into(),
        },
    )
    .unwrap_err();
    let compared = diff::run(
        &ctx,
        &DiffInput {
            before: "one".into(),
            after: "two".into(),
        },
    )
    .unwrap_err();

    for failure in [checked, compared] {
        assert_eq!(failure.code, "context.memory_outdated");
        let commands: Vec<_> = failure
            .fix_actions
            .iter()
            .filter_map(|f| f.command.as_deref())
            .collect();
        assert_eq!(commands, ["ivar memory status"]);
    }
}
