//! Text checks over the writer guard preflight of the shipped
//! `ivar-execute-approved-plan` skill.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::execute_skill_text::routing_text;

/// A feature that promotes every repository (or a hall with one) has no
/// unpromoted checkout to deny, so the preflight's negative probe must have
/// another target outside the feature's writable set.
#[test]
fn the_guard_preflight_has_a_denied_target_when_every_repository_is_promoted() {
    let routing = routing_text();
    assert!(routing.contains("when every repository is promoted"));
    assert!(routing.contains("outside the feature's writable set"));
    assert!(routing.contains("another repository's default-branch checkout"));
    assert!(routing.contains("`.ivar/` outside the feature"));
}
