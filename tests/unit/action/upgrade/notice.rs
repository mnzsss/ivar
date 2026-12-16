#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;
use crate::action::upgrade::cache::{self, CacheEntry};
use crate::domain::upgrade::{CHECK_INTERVAL_SECS, NoticeContext, Version};
use crate::error::Failure;
use crate::infra::release::LatestRelease;
use crate::test_support::utf8_temp_dir;

#[derive(Clone)]
struct Fake {
    calls: Arc<AtomicUsize>,
    answer: Result<String, &'static str>,
}

impl LatestRelease for Fake {
    fn latest_location(&self, _timeout: Duration) -> Result<String, Failure> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.answer
            .clone()
            .map_err(|code| Failure::failed(code, "fake"))
    }
}

fn fake(answer: Result<&str, &'static str>) -> Fake {
    Fake {
        calls: Arc::new(AtomicUsize::new(0)),
        answer: answer.map(str::to_owned),
    }
}

fn on() -> NoticeContext {
    NoticeContext {
        stderr_tty: true,
        release_build: true,
        ..NoticeContext::default()
    }
}

fn current() -> Version {
    Version::parse("0.12.0").unwrap()
}

const NOW: u64 = 100 * CHECK_INTERVAL_SECS;
const TAG_13: &str = "https://github.com/mnzsss/ivar/releases/tag/v0.13.0";

fn finish(notice: Notice) -> String {
    let mut out = Vec::new();
    notice.finish(&mut out);
    String::from_utf8(out).unwrap()
}

#[test]
fn a_fresh_cache_with_a_newer_version_prints_one_line_and_never_calls_out() {
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("update-check.json");
    cache::write(
        &path,
        &CacheEntry {
            last_checked_at: NOW - 1,
            latest_version: Some("0.13.0".to_owned()),
        },
    );
    let source = fake(Ok(TAG_13));
    let calls = Arc::clone(&source.calls);

    let out = finish(Notice::start_with(
        &on(),
        source,
        Some(path),
        NOW,
        current(),
        Duration::from_secs(5),
    ));

    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(out.lines().count(), 1, "{out}");
    assert!(
        out.contains("0.13.0") && out.contains("ivar upgrade"),
        "{out}"
    );
}

#[test]
fn a_missing_cache_prints_nothing_now_and_records_the_latest_for_next_time() {
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("update-check.json");
    let source = fake(Ok(TAG_13));

    let out = finish(Notice::start_with(
        &on(),
        source,
        Some(path.clone()),
        NOW,
        current(),
        Duration::from_secs(5),
    ));

    assert_eq!(
        out, "",
        "the notice is decided from the cache read before the check"
    );
    assert_eq!(
        cache::read(&path),
        Some(CacheEntry {
            last_checked_at: NOW,
            latest_version: Some("0.13.0".to_owned())
        })
    );
}

#[test]
fn a_failed_check_still_claims_the_interval_and_keeps_the_old_answer() {
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("update-check.json");
    cache::write(
        &path,
        &CacheEntry {
            last_checked_at: 0,
            latest_version: Some("0.12.5".to_owned()),
        },
    );

    let out = finish(Notice::start_with(
        &on(),
        fake(Err("release.request_failed")),
        Some(path.clone()),
        NOW,
        current(),
        Duration::from_secs(5),
    ));

    assert!(out.contains("0.12.5"), "stale answer still shown: {out}");
    assert_eq!(
        cache::read(&path),
        Some(CacheEntry {
            last_checked_at: NOW,
            latest_version: Some("0.12.5".to_owned())
        })
    );
}

#[test]
fn a_disabled_context_neither_prints_nor_calls_nor_writes() {
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("update-check.json");
    let source = fake(Ok(TAG_13));
    let calls = Arc::clone(&source.calls);
    let off = NoticeContext {
        opted_out: true,
        ..on()
    };

    let out = finish(Notice::start_with(
        &off,
        source,
        Some(path.clone()),
        NOW,
        current(),
        Duration::from_secs(5),
    ));

    assert_eq!(out, "");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(cache::read(&path), None);
}

#[test]
fn no_cache_location_means_no_check() {
    let source = fake(Ok(TAG_13));
    let calls = Arc::clone(&source.calls);

    let out = finish(Notice::start_with(
        &on(),
        source,
        None,
        NOW,
        current(),
        Duration::from_secs(5),
    ));

    assert_eq!(out, "");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn finish_gives_up_at_the_deadline() {
    struct Blocked(std::sync::mpsc::Receiver<()>);
    impl LatestRelease for Blocked {
        fn latest_location(&self, _timeout: Duration) -> Result<String, Failure> {
            let _ = self.0.recv();
            Ok(TAG_13.to_owned())
        }
    }
    let (release, blocked) = std::sync::mpsc::channel();
    let (_dir, root) = utf8_temp_dir();
    let started = std::time::Instant::now();

    let _ = finish(Notice::start_with(
        &on(),
        Blocked(blocked),
        Some(root.join("c.json")),
        NOW,
        current(),
        Duration::from_millis(50),
    ));

    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
    drop(release);
}

#[test]
fn chat_upgrade_cold_read_snooze_ignore_and_advance() {
    use crate::action::upgrade::chat::{check_with, save_with};
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("update-check.json");
    let src = fake(Ok(TAG_13));
    let check = |now| {
        check_with(
            true,
            src.clone(),
            Some(path.clone()),
            now,
            current(),
            NOTICE_BUDGET,
        )
    };
    let v = Version::parse("0.13.0").unwrap();
    assert_eq!(check(NOW), Some(v));
    assert_eq!(check(NOW + 1), Some(v));
    assert_eq!(src.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        save_with(&path, current(), v, NOW, true).unwrap(),
        Some(NOW + 86400)
    );
    assert_eq!(check(NOW + 86399), None);
    assert_eq!(check(NOW + 86400), Some(v));
    assert_eq!(
        save_with(&path, current(), v, NOW + 86400, false).unwrap(),
        None
    );
    assert_eq!(check(NOW + 86401), None);
    assert!(cache::write(
        &path,
        &CacheEntry {
            last_checked_at: NOW + 86402,
            latest_version: Some("0.14.0".into())
        }
    ));
    assert_eq!(check(NOW + 86402), Version::parse("0.14.0"));
    assert!(save_with(&path, current(), v, NOW + 86402, false).is_err());
}

#[test]
fn chat_upgrade_races_terminal_and_rejects_invalid_preferences() {
    use crate::action::upgrade::chat::check_with;
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("update-check.json");
    let src = fake(Ok(TAG_13));
    let check = |enabled, now| {
        check_with(
            enabled,
            src.clone(),
            Some(path.clone()),
            now,
            current(),
            NOTICE_BUDGET,
        )
    };
    assert_eq!(check(false, NOW), None);
    assert!(!path.exists());
    let pending = Notice::start_with(
        &on(),
        src.clone(),
        Some(path.clone()),
        NOW,
        current(),
        NOTICE_BUDGET,
    );
    let _ = check(true, NOW);
    assert_eq!(finish(pending), "");
    assert_eq!(src.calls.load(Ordering::SeqCst), 1);
    std::fs::write(root.join("chat-upgrade.json"), br#"{"version":"0.13.0"}"#).unwrap();
    assert!(check(true, NOW + 1).is_some());
    assert!(check(true, NOW + CHECK_INTERVAL_SECS).is_some());
    assert_eq!(src.calls.load(Ordering::SeqCst), 2);
    assert!(check(true, NOW - 1).is_some());
    assert_eq!(src.calls.load(Ordering::SeqCst), 3);
}

#[test]
fn chat_upgrade_wire_contract() {
    use crate::action::upgrade::chat::{Input, run_with};
    use serde_json::json;
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("update-check.json");
    let src = fake(Ok(TAG_13));
    let invoke = |op, p| run_with(op, true, src.clone(), p, NOW, current(), NOTICE_BUDGET);
    let call = |op| serde_json::to_value(invoke(op, Some(path.clone())).unwrap()).unwrap();
    assert_eq!(
        call(Input::Check),
        json!({"ok":true,"action":"available","current":"0.12.0","latest":"0.13.0"})
    );
    assert_eq!(
        call(Input::Later {
            version: "0.13.0".into()
        }),
        json!({"ok":true,"action":"saved","version":"0.13.0","until":NOW+86400})
    );
    assert_eq!(call(Input::Check), json!({"ok":true,"action":"quiet"}));
    assert_eq!(
        call(Input::Ignore {
            version: "0.13.0".into()
        }),
        json!({"ok":true,"action":"saved","version":"0.13.0","until":null})
    );
    let stale = invoke(
        Input::Ignore {
            version: "0.14.0".into(),
        },
        Some(path.clone()),
    )
    .unwrap_err();
    assert_eq!(
        serde_json::to_value(stale).unwrap(),
        json!({"ok":false,"kind":"blocked","code":"upgrade.notice_stale","what":"update offer changed"})
    );
    let err = invoke(
        Input::Later {
            version: "0.13.0".into(),
        },
        None,
    )
    .unwrap_err();
    assert_eq!(
        serde_json::to_value(err).unwrap(),
        json!({"ok":false,"kind":"failed","code":"upgrade.notice_write","what":"could not save update choice"})
    );
    assert_eq!(src.calls.load(Ordering::SeqCst), 1);
    let code = include_str!("../../../../src/action/upgrade/chat.rs");
    for forbidden in [
        "upgrade_with(",
        "command::upgrade",
        "proc::",
        "std::process",
        "upgrade_plan(",
    ] {
        assert!(!code.contains(forbidden));
    }
}

#[test]
fn chat_upgrade_failures_stay_silent_and_keep_the_reservation() {
    use crate::action::upgrade::chat::check_with;
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("update-check.json");
    let src = fake(Err("net"));
    let check = |now| {
        check_with(
            true,
            src.clone(),
            Some(path.clone()),
            now,
            current(),
            NOTICE_BUDGET,
        )
    };
    assert_eq!(check(NOW), None);
    assert_eq!(check(NOW + 1), None);
    assert_eq!(src.calls.load(Ordering::SeqCst), 1);
    std::fs::write(&path, b"not json").unwrap();
    assert_eq!(check(NOW + 2), None);
    assert_eq!(
        check_with(true, src.clone(), None, NOW, current(), NOTICE_BUDGET),
        None
    );
}

#[test]
fn chat_upgrade_busy_lock_never_queries() {
    use crate::action::upgrade::chat::check_with;
    let (_dir, root) = utf8_temp_dir();
    let path = root.join("update-check.json");
    let _held = cache::acquire(&path).unwrap();
    let src = fake(Ok(TAG_13));
    assert_eq!(
        check_with(true, src.clone(), Some(path), NOW, current(), NOTICE_BUDGET),
        None
    );
    assert_eq!(src.calls.load(Ordering::SeqCst), 0);
}
