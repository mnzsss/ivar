#![cfg(unix)]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::infra::fs::{create_symlink, read_text, write_text};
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

#[test]
fn a_copy_beside_the_target_takes_its_place() {
    for old in [Some("old"), None] {
        let (_guard, root) = utf8_temp_dir();
        let staged = dir_with(&root, "staged", "new");
        let folder = root.join("skills");
        ensure_dir(&folder).unwrap();
        let target = match old {
            Some(text) => dir_with(&folder, "target", text),
            None => folder.join("target"),
        };

        swap_by_copy(&staged, &target).unwrap();

        assert_eq!(text_in(&target).as_deref(), Some("new"));
        let names: Vec<_> = fs_err::read_dir(folder.as_std_path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(names, ["target"]);
    }
}

#[test]
fn a_copy_that_fails_leaves_the_target_alone() {
    let (_guard, root) = utf8_temp_dir();
    let staged = dir_with(&root, "staged", "new");
    let outside = dir_with(&root, "outside", "secret");
    create_symlink(&outside, &staged.join("out")).unwrap();
    let folder = root.join("skills");
    ensure_dir(&folder).unwrap();
    let target = dir_with(&folder, "target", "old");

    assert!(swap_by_copy(&staged, &target).is_err());

    assert_eq!(text_in(&target).as_deref(), Some("old"));
    let names: Vec<_> = fs_err::read_dir(folder.as_std_path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["target"]);
}

#[cfg(target_os = "linux")]
#[test]
fn two_file_systems_do_not_stop_the_swap() {
    use std::os::unix::fs::MetadataExt;

    let shm = Utf8Path::new("/dev/shm");
    let (_guard, root) = utf8_temp_dir();
    let Ok(shm_meta) = fs_err::metadata(shm.as_std_path()) else {
        return;
    };
    let Ok(root_meta) = fs_err::metadata(root.as_std_path()) else {
        return;
    };
    if shm_meta.dev() == root_meta.dev() {
        return;
    }
    let scratch = shm.join(format!("ivar-swap-{}", uuid::Uuid::new_v4()));
    if ensure_dir(&scratch).is_err() {
        return;
    }
    let _cleanup = TempDirAt(scratch.clone());

    for old in [Some("old"), None] {
        let name = if old.is_some() { "with" } else { "without" };
        let staged = dir_with(&scratch, name, "new");
        let target = match old {
            Some(text) => dir_with(&root, name, text),
            None => root.join(name),
        };

        swap_into_place(&staged, &target).unwrap();

        assert_eq!(text_in(&target).as_deref(), Some("new"));
    }
}

/// Removes a folder on drop, for a test that writes outside its own folder.
#[cfg(target_os = "linux")]
struct TempDirAt(Utf8PathBuf);

#[cfg(target_os = "linux")]
impl Drop for TempDirAt {
    fn drop(&mut self) {
        let _ = fs_err::remove_dir_all(self.0.as_std_path());
    }
}
