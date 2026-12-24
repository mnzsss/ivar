//! The read-only guard: clearing write bits, restoring them, and lifting it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::test_support::utf8_temp_dir;

#[cfg(unix)]
#[test]
fn chmod_clears_write_bits_for_read_only_worktrees() {
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("f.txt");
    write_text(&path, "x").unwrap();

    let current_mode = stat(&path).unwrap().unwrap().permissions().mode();
    chmod(&path, current_mode & !0o222).unwrap();

    let mode = stat(&path).unwrap().unwrap().permissions().mode();
    assert_eq!(mode & 0o222, 0);

    // Restore so TempDir can clean up.
    chmod(&path, current_mode).unwrap();
}

// -- the read-only guard: unix_mode / clear_write_bits / restore_write_bits

#[cfg(unix)]
#[test]
fn unix_mode_reports_mode_bits_or_absence() {
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("f.txt");
    write_text(&path, "x").unwrap();

    let mode = unix_mode(&path).unwrap().unwrap();
    assert_ne!(mode & 0o222, 0, "a freshly written file is writable");
    assert_eq!(unix_mode(&root.join("missing")).unwrap(), None);
}

#[cfg(unix)]
#[test]
fn clear_write_bits_removes_them_and_is_idempotent() {
    use std::os::unix::fs::MetadataExt;

    let (_dir, root) = utf8_temp_dir();
    let path = root.join("f.txt");
    write_text(&path, "x").unwrap();
    let original = unix_mode(&path).unwrap().unwrap();

    clear_write_bits(&path).unwrap();
    assert_eq!(unix_mode(&path).unwrap().unwrap() & 0o222, 0);

    // Idempotent: the second call must not even touch the inode.
    let ino = fs_err::symlink_metadata(path.as_std_path()).unwrap().ino();
    clear_write_bits(&path).unwrap();
    assert_eq!(
        fs_err::symlink_metadata(path.as_std_path()).unwrap().ino(),
        ino,
        "an already-guarded path must not be re-chmodded"
    );

    // Restore so TempDir can clean up.
    chmod(&path, original).unwrap();
}

/// A lift that restored `mode | 0o222` handed a 755 worktree back as 777 —
/// world-writable, and left that way if the process died mid-lift. Only the
/// owner's bit comes back, which is the one ivar runs as.
#[cfg(unix)]
#[test]
fn restore_write_bits_never_widens_past_the_owner() {
    let (_dir, root) = utf8_temp_dir();
    let dir = root.join("worktree");
    ensure_dir(&dir).unwrap();
    chmod(&dir, 0o755).unwrap();

    clear_write_bits(&dir).unwrap();
    assert_eq!(unix_mode(&dir).unwrap().unwrap() & 0o777, 0o555);
    restore_write_bits(&dir).unwrap();

    assert_eq!(
        unix_mode(&dir).unwrap().unwrap() & 0o777,
        0o755,
        "the lift must not hand back group or other write"
    );

    // A group-writable path comes back owner-writable: the guard does not
    // record what it cleared, and widening is the worse of the two errors.
    chmod(&dir, 0o664).unwrap();
    clear_write_bits(&dir).unwrap();
    restore_write_bits(&dir).unwrap();
    assert_eq!(unix_mode(&dir).unwrap().unwrap() & 0o777, 0o644);
}

#[cfg(unix)]
#[test]
fn restore_write_bits_undoes_the_guard_and_is_idempotent() {
    use std::os::unix::fs::MetadataExt;

    let (_dir, root) = utf8_temp_dir();
    let path = root.join("f.txt");
    write_text(&path, "x").unwrap();
    chmod(&path, 0o644).unwrap();
    let original = unix_mode(&path).unwrap().unwrap();

    clear_write_bits(&path).unwrap();
    restore_write_bits(&path).unwrap();
    assert_eq!(
        unix_mode(&path).unwrap().unwrap(),
        original,
        "a lift must hand back the mode the guard took, bit for bit"
    );

    let ino = fs_err::symlink_metadata(path.as_std_path()).unwrap().ino();
    restore_write_bits(&path).unwrap();
    assert_eq!(
        fs_err::symlink_metadata(path.as_std_path()).unwrap().ino(),
        ino,
        "an already-writable path must not be re-chmodded"
    );
}

#[cfg(unix)]
#[test]
fn partial_write_guard_lift_failure_restores_already_lifted_worktree() {
    let (_dir, root) = utf8_temp_dir();
    let dir1 = root.join("worktree1");
    ensure_dir(&dir1).unwrap();
    chmod(&dir1, 0o755).unwrap();
    clear_write_bits(&dir1).unwrap();
    let before = unix_mode(&dir1).unwrap();

    let unreadable_dir = root.join("unreadable");
    fs_err::create_dir_all(unreadable_dir.as_std_path()).unwrap();
    let file_inside = unreadable_dir.join("file.txt");
    write_text(&file_inside, "test").unwrap();
    chmod(&unreadable_dir, 0o000).unwrap();

    let result = LiftedGuard::lift(&[&dir1, &file_inside]);
    assert!(result.is_err(), "lift must fail on inaccessible path");

    chmod(&unreadable_dir, 0o755).unwrap();

    let after = unix_mode(&dir1).unwrap();
    assert_eq!(
        before, after,
        "already lifted worktree must be restored if lift fails on a later worktree"
    );
}

#[cfg(unix)]
#[test]
fn exact_mode_restoration_preserves_original_permission_bits() {
    let (_dir, root) = utf8_temp_dir();
    let dir = root.join("worktree");
    ensure_dir(&dir).unwrap();
    chmod(&dir, 0o500).unwrap();
    let before = unix_mode(&dir).unwrap().unwrap();
    assert_eq!(before & 0o777, 0o500);

    {
        let _lifted = LiftedGuard::lift(&[&dir]).expect("lift");
    }

    let after = unix_mode(&dir).unwrap().unwrap();
    assert_eq!(
        after & 0o777,
        0o500,
        "exact mode bits 0o500 must be restored, not altered to 0o555"
    );
}

#[cfg(unix)]
#[test]
fn lifted_guard_restores_the_exact_mode_on_drop() {
    let (_dir, root) = utf8_temp_dir();
    let dir = root.join("worktree");
    ensure_dir(&dir).unwrap();
    chmod(&dir, 0o755).unwrap();
    clear_write_bits(&dir).unwrap();

    let cleared_mode = unix_mode(&dir).unwrap().unwrap();
    assert_eq!(cleared_mode & 0o777, 0o555);
    assert_eq!(cleared_mode & 0o222, 0);

    {
        let _guard = LiftedGuard::lift(&[&dir]).expect("lift");
        let during_mode = unix_mode(&dir).unwrap().unwrap();
        assert_eq!(during_mode & 0o200, 0o200);
    }

    let restored_mode = unix_mode(&dir).unwrap().unwrap();
    assert_eq!(restored_mode & 0o777, 0o555);
}

#[cfg(unix)]
#[test]
fn lifted_guard_restores_on_early_return() {
    let (_dir, root) = utf8_temp_dir();
    let dir = root.join("worktree");
    ensure_dir(&dir).unwrap();
    chmod(&dir, 0o755).unwrap();
    clear_write_bits(&dir).unwrap();
    let before = unix_mode(&dir).unwrap().unwrap();

    let helper = |path: &camino::Utf8Path| -> Result<(), &'static str> {
        let _guard = LiftedGuard::lift(&[path]).map_err(|_| "lift failed")?;
        Err("early error")
    };

    let res = helper(&dir);
    assert!(res.is_err());

    let after = unix_mode(&dir).unwrap().unwrap();
    assert_eq!(
        after, before,
        "guard must be restored on early return from function"
    );
}

#[cfg(unix)]
#[test]
fn lifted_guard_lifting_an_unguarded_path_records_nothing() {
    let (_dir, root) = utf8_temp_dir();
    let dir = root.join("worktree");
    ensure_dir(&dir).unwrap();
    chmod(&dir, 0o755).unwrap();
    let before = unix_mode(&dir).unwrap().unwrap();
    assert_eq!(before & 0o777, 0o755);

    {
        let _guard = LiftedGuard::lift(&[&dir]).expect("lift");
    }

    let after = unix_mode(&dir).unwrap().unwrap();
    assert_eq!(after & 0o777, 0o755);
}

#[cfg(unix)]
#[test]
fn lifted_guard_lifting_an_absent_path_is_not_an_error() {
    let (_dir, root) = utf8_temp_dir();
    let absent = root.join("nonexistent");

    let result = LiftedGuard::lift(&[&absent]);
    assert!(result.is_ok());
}
