#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::test_support::utf8_temp_dir;

#[test]
fn absent_file_is_ok_none_not_an_error() {
    let (_dir, root) = utf8_temp_dir();
    let missing = root.join("does-not-exist.txt");

    assert_eq!(read_text(&missing).unwrap(), None);
    assert_eq!(read_bytes(&missing).unwrap(), None);
    assert_eq!(stat(&missing).unwrap().map(|_| ()), None);
    assert_eq!(read_symlink(&missing).unwrap(), SymlinkTarget::Absent);
}

#[test]
fn read_symlink_reports_present_but_not_a_symlink_as_a_permanent_answer() {
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("real-file.txt");
    write_text(&path, "not a link").unwrap();

    assert_eq!(read_symlink(&path).unwrap(), SymlinkTarget::NotASymlink);

    let dir = root.join("real-dir");
    ensure_dir(&dir).unwrap();
    assert_eq!(read_symlink(&dir).unwrap(), SymlinkTarget::NotASymlink);
}

#[test]
fn read_symlink_resolves_a_real_symlink() {
    let (_dir, root) = utf8_temp_dir();
    let target = root.join("target.txt");
    write_text(&target, "x").unwrap();
    let link = root.join("link");
    create_symlink(&target, &link).unwrap();

    assert_eq!(read_symlink(&link).unwrap(), SymlinkTarget::Target(target));
}

#[test]
fn canonicalize_resolves_symlinks_and_normalizes_paths() {
    let (_dir, root) = utf8_temp_dir();
    let target = root.join("target_dir");
    ensure_dir(&target).unwrap();
    let link = root.join("link_dir");
    create_symlink(&target, &link).unwrap();

    let canonical_target = canonicalize(&target).unwrap();
    let canonical_link = canonicalize(&link).unwrap();
    assert_eq!(canonical_link, canonical_target);
}

#[test]
fn a_path_below_a_file_is_not_a_folder() {
    let (_dir, root) = utf8_temp_dir();
    write_text(&root.join("file"), "x").unwrap();

    assert!(!is_real_dir(&root.join("file/below")).unwrap());
}

#[cfg(unix)]
#[test]
fn unreadable_file_is_a_hard_error_not_absent() {
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("secret.txt");
    write_text(&path, "shh").unwrap();
    fs_err::set_permissions(path.as_std_path(), std::fs::Permissions::from_mode(0o000)).unwrap();

    let result = read_text(&path);

    // Restore permissions so TempDir can clean up.
    fs_err::set_permissions(path.as_std_path(), std::fs::Permissions::from_mode(0o644)).unwrap();

    assert!(
        matches!(result, Err(Error::Read { .. })),
        "expected a hard read error, got {result:?}"
    );
}

#[test]
fn write_atomic_replaces_content_and_leaves_no_temp_file() {
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("state.json");

    write_atomic(&path, b"first").unwrap();
    assert_eq!(read_bytes(&path).unwrap().unwrap(), b"first");

    write_atomic(&path, b"second").unwrap();
    assert_eq!(read_bytes(&path).unwrap().unwrap(), b"second");

    let leftovers: Vec<_> = read_dir(&root)
        .unwrap()
        .into_iter()
        .filter(|entry| entry != &path)
        .collect();
    assert!(leftovers.is_empty(), "leftover temp files: {leftovers:?}");
}

#[test]
fn write_atomic_never_leaves_a_half_written_file_on_the_happy_path() {
    // There is no window in which `path` exists with partial content: the
    // temp file is fully written before the rename, and rename is atomic.
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("state.json");
    let payload = vec![b'x'; 64 * 1024];

    write_atomic(&path, &payload).unwrap();

    assert_eq!(read_bytes(&path).unwrap().unwrap(), payload);
}

#[test]
fn replace_symlink_is_never_observed_missing_or_pointing_elsewhere() {
    // What `replace_symlink` actually guarantees (see its doc comment):
    // `rename()` never leaves `link` momentarily absent, so a reader must
    // never see `Ok(None)` (`ENOENT`) mid-replace, and every *successful*
    // read must name one of the two real targets, never a temp path or
    // garbage.
    //
    // What it does NOT guarantee, measured independently on macOS/APFS
    // (plain `std::fs`, no `fs-err`, no `ivar` code): a concurrent reader
    // resolving the link can still hit a transient error — three runs of
    // 300 concurrent replaces against one reader measured
    // `reads=1466 readlink_err=34 lstat_err=0 stat_err=22 open_err=14`.
    // `read_symlink` retries its own `readlink` call for exactly this
    // (and that retry alone cleared it completely over 300k+ iterations
    // in isolation), but this test still tolerates an `Err` surfacing
    // here rather than asserting zero errors — a wish is not a
    // guarantee, and the retry count is bounded, not infinite.
    let (_dir, root) = utf8_temp_dir();
    let target_a = root.join("a");
    let target_b = root.join("b");
    write_text(&target_a, "a").unwrap();
    write_text(&target_b, "b").unwrap();

    let link = root.join("link");
    create_symlink(&target_a, &link).unwrap();

    let observed_missing = Arc::new(AtomicBool::new(false));
    let observed_wrong = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));

    let reader = {
        let link = link.clone();
        let target_a = target_a.clone();
        let target_b = target_b.clone();
        let observed_missing = Arc::clone(&observed_missing);
        let observed_wrong = Arc::clone(&observed_wrong);
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                match read_symlink(&link) {
                    Ok(SymlinkTarget::Absent) => {
                        observed_missing.store(true, Ordering::Relaxed);
                    }
                    Ok(SymlinkTarget::NotASymlink) => {
                        observed_wrong.store(true, Ordering::Relaxed);
                    }
                    Ok(SymlinkTarget::Target(observed))
                        if observed != target_a && observed != target_b =>
                    {
                        observed_wrong.store(true, Ordering::Relaxed);
                    }
                    Ok(SymlinkTarget::Target(_)) => {}
                    // A transient resolution error (see the test comment
                    // above) — neither "missing" nor "wrong", so it does
                    // not fail the assertions this test makes.
                    Err(_) => {}
                }
            }
        })
    };

    for iteration in 0..200 {
        let target = if iteration % 2 == 0 {
            &target_b
        } else {
            &target_a
        };
        replace_symlink(target, &link).unwrap();
    }

    stop.store(true, Ordering::Relaxed);
    reader.join().unwrap();

    assert!(
        !observed_missing.load(Ordering::Relaxed),
        "a reader observed the symlink missing mid-replace"
    );
    assert!(
        !observed_wrong.load(Ordering::Relaxed),
        "a reader observed a target other than the two real ones"
    );
    assert!(matches!(
        read_symlink(&link).unwrap(),
        SymlinkTarget::Target(_)
    ));
}

#[cfg(unix)]
#[test]
fn replace_symlink_if_changed_is_a_no_op_when_the_target_is_unchanged() {
    use std::os::unix::fs::MetadataExt;

    let (_dir, root) = utf8_temp_dir();
    let target = root.join("target");
    write_text(&target, "x").unwrap();
    let link = root.join("link");
    create_symlink(&target, &link).unwrap();

    let before_ino = fs_err::symlink_metadata(link.as_std_path()).unwrap().ino();

    replace_symlink_if_changed(&target, &link).unwrap();

    let after_ino = fs_err::symlink_metadata(link.as_std_path()).unwrap().ino();
    assert_eq!(
        before_ino, after_ino,
        "an unchanged target must not rename the link — same inode"
    );
}

#[cfg(unix)]
#[test]
fn replace_symlink_if_changed_replaces_when_the_target_differs() {
    use std::os::unix::fs::MetadataExt;

    let (_dir, root) = utf8_temp_dir();
    let target_a = root.join("a");
    let target_b = root.join("b");
    write_text(&target_a, "a").unwrap();
    write_text(&target_b, "b").unwrap();
    let link = root.join("link");
    create_symlink(&target_a, &link).unwrap();

    let before_ino = fs_err::symlink_metadata(link.as_std_path()).unwrap().ino();

    replace_symlink_if_changed(&target_b, &link).unwrap();

    let after_ino = fs_err::symlink_metadata(link.as_std_path()).unwrap().ino();
    assert_ne!(
        before_ino, after_ino,
        "a changed target must rename the link — different inode"
    );
    assert_eq!(
        read_symlink(&link).unwrap(),
        SymlinkTarget::Target(target_b)
    );
}

#[test]
fn read_dir_is_sorted() {
    let (_dir, root) = utf8_temp_dir();
    for name in ["c", "a", "b"] {
        write_text(&root.join(name), name).unwrap();
    }

    let entries: Vec<_> = read_dir(&root)
        .unwrap()
        .into_iter()
        .map(|path| path.file_name().unwrap().to_owned())
        .collect();

    assert_eq!(
        entries,
        vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]
    );
}

#[test]
fn ensure_dir_is_idempotent() {
    let (_dir, root) = utf8_temp_dir();
    let nested = root.join("a").join("b").join("c");

    ensure_dir(&nested).unwrap();
    ensure_dir(&nested).unwrap();

    assert!(is_dir(&nested).unwrap());
}

#[test]
fn remove_path_is_idempotent_and_recursive() {
    let (_dir, root) = utf8_temp_dir();
    let nested = root.join("a").join("b");
    ensure_dir(&nested).unwrap();
    write_text(&nested.join("f.txt"), "x").unwrap();

    remove_path(&root.join("a")).unwrap();
    assert!(!exists(&root.join("a")).unwrap());

    // Removing it again is success, not an error.
    remove_path(&root.join("a")).unwrap();
}

#[test]
fn prune_empty_parents_reclaims_a_nested_prefix_up_to_the_boundary() {
    let (_dir, root) = utf8_temp_dir();
    let leaf = root.join("repo").join("feat").join("login");
    ensure_dir(&leaf).unwrap();

    remove_path(&leaf).unwrap();
    prune_empty_parents(&leaf, &root.join("repo"));

    assert!(!exists(&root.join("repo/feat")).unwrap());
    // The boundary itself is never removed, empty or not.
    assert!(is_dir(&root.join("repo")).unwrap());
}

#[test]
fn prune_empty_parents_stops_at_a_prefix_a_sibling_still_occupies() {
    let (_dir, root) = utf8_temp_dir();
    let boundary = root.join("repo");
    let leaf = boundary.join("feat").join("login");
    let sibling = boundary.join("feat").join("signup");
    ensure_dir(&leaf).unwrap();
    ensure_dir(&sibling).unwrap();

    remove_path(&leaf).unwrap();
    prune_empty_parents(&leaf, &boundary);

    assert!(is_dir(&sibling).unwrap());
    assert!(is_dir(&boundary.join("feat")).unwrap());
}

#[test]
fn prune_empty_parents_never_walks_outside_the_boundary() {
    let (_dir, root) = utf8_temp_dir();
    let outside = root.join("elsewhere").join("leaf");
    ensure_dir(&outside).unwrap();
    let boundary = root.join("repo");
    ensure_dir(&boundary).unwrap();

    remove_path(&outside).unwrap();
    prune_empty_parents(&outside, &boundary);

    // `outside` is not under `boundary`, so nothing was pruned.
    assert!(is_dir(&root.join("elsewhere")).unwrap());
}

#[test]
fn remove_path_unlinks_a_symlink_without_following_it() {
    let (_dir, root) = utf8_temp_dir();
    let real_dir = root.join("real");
    ensure_dir(&real_dir).unwrap();
    write_text(&real_dir.join("keep.txt"), "keep").unwrap();

    let link = root.join("link-to-real");
    create_symlink(&real_dir, &link).unwrap();

    remove_path(&link).unwrap();

    assert!(!exists(&link).unwrap());
    assert!(exists(&real_dir.join("keep.txt")).unwrap());
}

#[test]
fn rename_moves_a_directory() {
    let (_dir, root) = utf8_temp_dir();
    let from = root.join("from");
    fs_err::create_dir_all(from.as_std_path()).unwrap();
    write_text(&from.join("keep.txt"), "x").unwrap();
    let to = root.join("to");

    rename(&from, &to).unwrap();

    assert!(!exists(&from).unwrap());
    assert!(is_file(&to.join("keep.txt")).unwrap());
}

#[test]
fn not_utf8_error_converts_to_a_blocked_failure() {
    let failure: Failure = Error::NotUtf8 {
        display: "bad".to_owned(),
    }
    .into();
    assert_eq!(failure.code, "fs.not_utf8");
}

// -- write_sensitive_atomic -------------------------------------------------

#[test]
fn write_sensitive_atomic_creates_parent_and_writes_content() {
    let (_dir, root) = utf8_temp_dir();
    let secret_path = root.join("nested").join("secrets").join("mcp.env");

    write_sensitive_atomic(&secret_path, b"TEST_KEY=\"secret_val\"\n").unwrap();
    assert_eq!(
        read_text(&secret_path).unwrap().as_deref(),
        Some("TEST_KEY=\"secret_val\"\n")
    );

    #[cfg(unix)]
    {
        let mode = stat(&secret_path).unwrap().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn write_sensitive_atomic_overwrites_existing_atomically() {
    let (_dir, root) = utf8_temp_dir();
    let secret_path = root.join("mcp.env");

    write_sensitive_atomic(&secret_path, b"KEY1=\"val1\"\n").unwrap();
    write_sensitive_atomic(&secret_path, b"KEY2=\"val2\"\n").unwrap();

    assert_eq!(
        read_text(&secret_path).unwrap().as_deref(),
        Some("KEY2=\"val2\"\n")
    );

    #[cfg(unix)]
    {
        let mode = stat(&secret_path).unwrap().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}

#[test]
fn copy_dir_recreates_internal_relative_symlinks_inside_the_destination() {
    let (_dir, root) = utf8_temp_dir();
    let src = root.join("src");
    let dst = root.join("dst");
    ensure_dir(&src).unwrap();
    write_atomic(&src.join("SKILL.md"), b"body").unwrap();
    create_symlink(Utf8Path::new("SKILL.md"), &src.join("AGENTS.md")).unwrap();
    create_symlink(Utf8Path::new("SKILL.md"), &src.join("CLAUDE.md")).unwrap();

    copy_dir(&src, &dst).unwrap();

    for name in ["AGENTS.md", "CLAUDE.md"] {
        assert_eq!(
            read_symlink(&dst.join(name)).unwrap(),
            SymlinkTarget::Target(Utf8PathBuf::from("SKILL.md"))
        );
        assert_eq!(read_text(&dst.join(name)).unwrap().as_deref(), Some("body"));
    }
    assert_eq!(
        read_symlink(&root.join("SKILL.md")).unwrap(),
        SymlinkTarget::Absent
    );
}

#[test]
fn copy_dir_materialises_symlinks_that_escape_the_source_tree() {
    let (_dir, root) = utf8_temp_dir();
    let src = root.join("src");
    let dst = root.join("dst");
    ensure_dir(&src).unwrap();
    write_atomic(&root.join("outside.md"), b"outside").unwrap();
    create_symlink(Utf8Path::new("../outside.md"), &src.join("link.md")).unwrap();

    copy_dir(&src, &dst).unwrap();

    assert_eq!(
        read_symlink(&dst.join("link.md")).unwrap(),
        SymlinkTarget::NotASymlink
    );
    assert_eq!(
        read_text(&dst.join("link.md")).unwrap().as_deref(),
        Some("outside")
    );
}

#[test]
fn copy_dir_rejects_a_symlink_to_an_ancestor_instead_of_recursing_forever() {
    let (_dir, root) = utf8_temp_dir();
    let src = root.join("src");
    ensure_dir(&src).unwrap();
    create_symlink(Utf8Path::new(".."), &src.join("loop")).unwrap();

    assert!(copy_dir(&src, &root.join("dst")).is_err());
}

#[cfg(unix)]
#[test]
fn remove_path_removes_a_tree_whose_directories_are_write_guarded() {
    let (_dir, root) = utf8_temp_dir();
    let worktree = root.join("repo/main");
    ensure_dir(&worktree.join("src")).unwrap();
    write_text(&worktree.join("src/lib.rs"), "x").unwrap();
    clear_write_bits(&worktree).unwrap();
    clear_write_bits(&worktree.join("src")).unwrap();

    remove_path(&root.join("repo")).unwrap();

    assert!(!exists(&root.join("repo")).unwrap());
}

#[cfg(unix)]
#[test]
fn remove_path_leaves_a_hardlinked_file_outside_the_tree_read_only() {
    let (_dir, root) = utf8_temp_dir();
    let store_file = root.join("store/blob");
    ensure_dir(&root.join("store")).unwrap();
    write_text(&store_file, "x").unwrap();
    clear_write_bits(&store_file).unwrap();
    let worktree = root.join("repo/main");
    ensure_dir(&worktree).unwrap();
    std::fs::hard_link(&store_file, worktree.join("blob")).unwrap();
    clear_write_bits(&worktree).unwrap();

    remove_path(&root.join("repo")).unwrap();

    assert!(!exists(&root.join("repo")).unwrap());
    let mode = std::fs::metadata(&store_file).unwrap().permissions().mode();
    assert_eq!(mode & 0o222, 0);
}

#[test]
fn remove_empty_dir_removes_empty_dir_and_tolerates_absent() {
    let (_dir, root) = utf8_temp_dir();
    let empty = root.join("empty");
    ensure_dir(&empty).unwrap();
    assert!(exists(&empty).unwrap());

    remove_empty_dir(&empty).unwrap();
    assert!(!exists(&empty).unwrap());

    // Absent path is success
    remove_empty_dir(&empty).unwrap();

    // Non-empty dir fails
    let non_empty = root.join("non_empty");
    ensure_dir(&non_empty).unwrap();
    write_text(&non_empty.join("child.txt"), "hello").unwrap();
    assert!(matches!(
        remove_empty_dir(&non_empty),
        Err(Error::Remove { .. })
    ));
}

#[test]
fn lock_exclusive_holds_a_second_locker_until_the_first_is_dropped() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("run.json.lock");
    let first = lock_exclusive(&path).unwrap();
    let released = Arc::new(AtomicBool::new(false));

    let waiter = {
        let (path, released) = (path.clone(), Arc::clone(&released));
        std::thread::spawn(move || {
            let _second = lock_exclusive(&path).unwrap();
            released.load(Ordering::SeqCst)
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(100));
    released.store(true, Ordering::SeqCst);
    drop(first);

    assert!(
        waiter.join().unwrap(),
        "the second lock was granted while the first was held"
    );
}

#[test]
fn try_lock_exclusive_returns_none_while_another_handle_holds_it() {
    let (_guard, dir) = crate::test_support::utf8_temp_dir();
    let path = dir.join("locks/nightly.lock");
    let first = try_lock_exclusive(&path).unwrap();
    assert!(first.is_some());
    assert!(try_lock_exclusive(&path).unwrap().is_none());
    drop(first);
    assert!(try_lock_exclusive(&path).unwrap().is_some());
}
