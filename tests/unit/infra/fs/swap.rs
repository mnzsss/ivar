#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::infra::fs::{read_text, write_text};
use crate::test_support::utf8_temp_dir;

/// `<root>/<name>/file` holding `text`.
fn dir_with(root: &Utf8Path, name: &str, text: &str) -> Utf8PathBuf {
    let dir = root.join(name);
    ensure_dir(&dir).unwrap();
    write_text(&dir.join("file"), text).unwrap();
    dir
}

fn text_in(dir: &Utf8Path) -> Option<String> {
    read_text(&dir.join("file")).unwrap()
}

#[test]
fn a_directory_moves_to_a_place_that_does_not_exist_yet() {
    let (_guard, root) = utf8_temp_dir();
    let staged = dir_with(&root, "staged", "new");
    let target = root.join("skills/lint");

    swap_into_place(&staged, &target).unwrap();

    assert_eq!(text_in(&target).as_deref(), Some("new"));
    assert_eq!(read_symlink(&staged).unwrap(), SymlinkTarget::Absent);
}

#[test]
fn the_directory_that_was_there_changes_places_with_the_new_one() {
    for swap in [swap_into_place, swap_by_renames] {
        let (_guard, root) = utf8_temp_dir();
        let staged = dir_with(&root, "staged", "new");
        let target = dir_with(&root, "target", "old");

        swap(&staged, &target).unwrap();

        assert_eq!(text_in(&target).as_deref(), Some("new"));
        assert_eq!(text_in(&staged).as_deref(), Some("old"));
    }
}

#[test]
fn a_swap_that_cannot_happen_leaves_the_target_alone() {
    for swap in [swap_into_place, swap_by_renames] {
        let (_guard, root) = utf8_temp_dir();
        let target = dir_with(&root, "target", "old");

        assert!(swap(&root.join("missing"), &target).is_err());

        assert_eq!(text_in(&target).as_deref(), Some("old"));
    }
}
