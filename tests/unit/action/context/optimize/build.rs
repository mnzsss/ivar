//! The proposal table: wording and path resolution.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use super::{Ground, usage_note};
use crate::domain::context::{
    ContextSource, Delivery, Observability, ObservabilityState, Owner, Scope, SourceClass,
};
use crate::store::layout::Layout;
use crate::test_support::hall_root;

#[test]
fn usage_is_worded_as_inferred_from_the_start_snapshot() {
    assert_eq!(
        usage_note(Some(2), 3),
        "in the start snapshot of 2 of 3 imported sessions (inferred)"
    );
    assert_eq!(usage_note(None, 0), "unknown");
}

#[test]
fn a_home_source_never_resolves_to_a_hall_file_of_the_same_path() {
    let (_g, root) = hall_root();
    std::fs::create_dir_all(root.join(".claude")).unwrap();
    std::fs::write(root.join(".claude/CLAUDE.md"), "@gone.md\n").unwrap();
    let layout = Layout::at(root);
    let source = ContextSource::new(
        SourceClass::External,
        ".claude/CLAUDE.md",
        Scope::User,
        Owner::User,
        Delivery::Always,
        ObservabilityState::Known(Observability::Inferred),
        b"@gone.md\n",
    );
    let ground = Ground {
        layout: &layout,
        repos: Vec::new(),
        sources: BTreeMap::from([(source.id.to_string(), source)]),
    };

    assert_eq!(ground.resolve(".claude/CLAUDE.md"), None);
}
