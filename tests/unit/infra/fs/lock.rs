#![allow(clippy::unwrap_used)]

use super::*;
use crate::test_support::utf8_temp_dir;

#[test]
fn try_lock_exclusive_takes_a_lock_held_only_for_an_instant() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join("locks/memory.lock");
    let held = try_lock_exclusive(&path).unwrap().unwrap();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(5));
        drop(held);
    });
    assert!(try_lock_exclusive(&path).unwrap().is_some());
    releaser.join().unwrap();
}

#[cfg(unix)]
#[test]
fn a_symlinked_lock_path_is_refused_and_its_target_keeps_its_content() {
    let (_guard, dir) = utf8_temp_dir();
    let target = dir.join("target");
    std::fs::write(&target, "keep me").unwrap();
    let link = dir.join("server.lock");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    assert!(lock_exclusive(&link).is_err());
    assert!(try_lock_exclusive(&link).is_err());
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "keep me");
}
