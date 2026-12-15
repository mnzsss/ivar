//! Unit tests for the hall capture proxy state file.
#![allow(clippy::unwrap_used)]

use super::*;
use crate::test_support::seeded_hall;

fn sample() -> ProxyState {
    ProxyState {
        proxy_id: "0b6c9c1e-3b1f-4c9b-9d6e-1f2a3b4c5d6e".to_owned(),
        pid: 7,
        pid_start: Some("123".to_owned()),
        port: 4242,
        base_url: "http://127.0.0.1:4242/tok".to_owned(),
        started_at: "2026-12-14T00:00:00Z".to_owned(),
    }
}

#[test]
fn write_then_read_round_trips() {
    let (_g, root) = seeded_hall();
    let layout = Layout::at(root);
    assert!(read(&layout).unwrap().is_none());
    write(&layout, &sample()).unwrap();
    assert_eq!(read(&layout).unwrap(), Some(sample()));
    assert!(remove(&layout).unwrap());
    assert!(!remove(&layout).unwrap());
}

#[cfg(unix)]
#[test]
fn the_file_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let (_g, root) = seeded_hall();
    let layout = Layout::at(root);
    write(&layout, &sample()).unwrap();
    let mode = std::fs::metadata(layout.capture_proxy_state().as_std_path())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}
