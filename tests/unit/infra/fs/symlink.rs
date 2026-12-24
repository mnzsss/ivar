#![allow(clippy::unwrap_used)]

use super::*;
use crate::test_support::canonical_temp_dir;

#[test]
fn a_link_and_what_it_points_at_are_two_entries() {
    let (_guard, dir) = canonical_temp_dir();
    std::fs::write(dir.join("file"), "x").unwrap();
    std::os::unix::fs::symlink(dir.join("file"), dir.join("link")).unwrap();

    assert!(is_same_entry(&dir.join("file"), &dir.join("file")).unwrap());
    assert!(is_same_entry(&dir.join("link"), &dir.join("link")).unwrap());
    assert!(!is_same_entry(&dir.join("link"), &dir.join("file")).unwrap());
}

#[test]
fn a_hard_link_is_the_same_entry_and_a_missing_path_is_none() {
    let (_guard, dir) = canonical_temp_dir();
    std::fs::write(dir.join("one"), "x").unwrap();
    std::fs::hard_link(dir.join("one"), dir.join("two")).unwrap();

    assert!(is_same_entry(&dir.join("one"), &dir.join("two")).unwrap());
    assert!(!is_same_entry(&dir.join("one"), &dir.join("absent")).unwrap());
    assert!(!is_same_entry(&dir.join("absent"), &dir.join("absent")).unwrap());
}
