#![allow(clippy::unwrap_used)]

use std::os::unix::fs::symlink;
use std::process::Command;

use super::*;
use crate::test_support::canonical_temp_dir;

#[test]
fn capture_paths_are_private_and_ignored_by_git() {
    let (_hall, root) = canonical_temp_dir();
    let layout = Layout::at(root);
    let id = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap();
    create_file(&layout, &id, "x.md").unwrap();

    let relative = format!(".ivar/context/captures/{id}/x.md");
    let file = layout.root().join(&relative);
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    for dir in [layout.captures_dir(), file.parent().unwrap().to_path_buf()] {
        assert_eq!(
            fs::metadata(dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }
    assert_eq!(
        list(&layout).unwrap(),
        [file.parent().unwrap().as_std_path()]
    );
    assert_eq!(list_files(&layout, &id).unwrap(), [file.as_std_path()]);
    assert!(create_file(&layout, &id, "../x.md").is_err());
    assert!(create_file(&layout, &id, "x.md").is_err());

    crate::store::gitignore::ensure(&layout).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(layout.root())
            .status()
            .unwrap()
            .success()
    );
    let ignored = Command::new("git")
        .args(["check-ignore", "-v", &relative])
        .current_dir(layout.root())
        .output()
        .unwrap();
    assert!(ignored.status.success());
    assert!(
        String::from_utf8(ignored.stdout)
            .unwrap()
            .contains(".ivar/*\t")
    );
}

#[test]
fn a_symlink_in_the_capture_path_is_never_used() {
    let (_hall, root) = canonical_temp_dir();
    let (_target, target) = canonical_temp_dir();
    let layout = Layout::at(root);
    fs::create_dir(layout.ivar_dir()).unwrap();
    symlink(&target, layout.ivar_dir().join("context")).unwrap();
    let id = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap();
    assert!(create_file(&layout, &id, "x.md").is_err());
    assert!(list(&layout).is_err());
    assert_eq!(forget(&layout).errors.len(), 1);
    assert_eq!(fs::read_dir(target).unwrap().count(), 0);
}
