#![allow(clippy::unwrap_used)]

use super::*;
use crate::test_support::utf8_temp_dir;

/// The walk stops at the ceiling, so a hall above it is never found.
#[test]
fn discovery_stops_at_the_ceiling() {
    let (_dir, root) = utf8_temp_dir();
    std::fs::write(root.join(MANIFEST_FILE_NAME), "{}").unwrap();
    let ceiling = root.join("tmp");
    let inner = ceiling.join("test-hall/sub");
    std::fs::create_dir_all(&inner).unwrap();

    assert!(discover_below(&inner, Some(&ceiling)).unwrap().is_none());
    assert!(discover_below(&inner, None).unwrap().is_some());
}

/// A ceiling that does not exist is ignored, as git ignores one.
#[test]
fn a_missing_ceiling_is_ignored() {
    let (_dir, root) = utf8_temp_dir();
    std::fs::write(root.join(MANIFEST_FILE_NAME), "{}").unwrap();
    let inner = root.join("a/b");
    std::fs::create_dir_all(&inner).unwrap();

    assert!(
        discover_below(&inner, Some(&root.join("nope")))
            .unwrap()
            .is_some()
    );
}

/// A ceiling that is not an ancestor of `from` is ignored, as git ignores one,
/// so a hall outside the temp dir is still found under the test default.
#[test]
fn a_ceiling_off_the_path_is_ignored() {
    let (_dir, root) = utf8_temp_dir();
    let hall = root.join("hall");
    let inner = hall.join("a/b");
    std::fs::create_dir_all(&inner).unwrap();
    std::fs::create_dir_all(root.join("elsewhere")).unwrap();
    std::fs::write(hall.join(MANIFEST_FILE_NAME), "{}").unwrap();

    assert!(
        discover_below(&inner, Some(&root.join("elsewhere")))
            .unwrap()
            .is_some()
    );
}
