#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Barrier;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use tempfile::TempDir;

use super::*;
use crate::test_support::utf8_temp_dir;

const NOW: f64 = 1_000_000.0;
const URL: &str = "https://mcp.linear.app/mcp";
const OTHER_URL: &str = "https://mcp.elsewhere.test/mcp";

fn token(access: &str, refresh: Option<&str>, expires_at: Option<f64>) -> McpToken {
    McpToken {
        server_url: URL.to_owned(),
        token_endpoint: "https://mcp.linear.app/token".to_owned(),
        resource: Some("https://mcp.linear.app/mcp".to_owned()),
        client_id: "client".to_owned(),
        client_secret: Some("client-secret".to_owned()),
        auth_mode: AuthMode::ClientSecretPost,
        access_token: access.to_owned(),
        refresh_token: refresh.map(str::to_owned),
        expires_at,
        account_label: None,
        login_id: None,
    }
}

fn response(refresh: Option<&str>) -> Tokens {
    Tokens {
        access_token: "new".to_owned(),
        refresh_token: refresh.map(str::to_owned),
        expires_at: Some(NOW + 3600.0),
        scope: None,
    }
}

fn never(_: &McpToken) -> Result<Tokens, Failure> {
    panic!("refresh must not run")
}

fn hall() -> (TempDir, Layout) {
    let (dir, root) = utf8_temp_dir();
    (dir, Layout::at(root))
}

fn hall_with(stored: &McpToken) -> (TempDir, Layout) {
    let (dir, layout) = hall();
    write(&layout, "linear", stored).unwrap();
    (dir, layout)
}

fn file_bytes(layout: &Layout) -> Vec<u8> {
    fs::read_bytes(&server_file(layout, "linear", "json"))
        .unwrap()
        .unwrap()
}

// -- the file -------------------------------------------------------------

#[test]
fn the_token_directory_is_under_the_secrets_dir() {
    assert_eq!(
        Layout::at("/hall").mcp_tokens_dir(),
        Utf8PathBuf::from("/hall/.ivar/secrets/mcp-tokens")
    );
}

#[test]
fn a_written_token_reads_back_equal() {
    let stored = token("a1", Some("r1"), Some(NOW));
    let (_dir, layout) = hall_with(&stored);

    assert_eq!(read(&layout, "linear").unwrap(), Some(stored));
}

#[test]
fn a_server_with_no_file_reads_as_none() {
    let (_dir, layout) = hall();

    assert_eq!(read(&layout, "linear").unwrap(), None);
}

#[cfg(unix)]
#[test]
fn the_token_file_is_owner_only() {
    let (_dir, layout) = hall_with(&token("a1", None, None));

    let mode = fs::unix_mode(&layout.mcp_tokens_dir().join("linear.json"))
        .unwrap()
        .unwrap();

    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn debug_shows_no_token_and_no_secret() {
    let stored = token("secret-access", Some("secret-refresh"), None);

    let shown = format!("{stored:?}");
    assert!(!shown.contains("secret-access"));
    assert!(!shown.contains("secret-refresh"));
}

#[cfg(unix)]
#[test]
fn a_file_others_can_read_is_refused() {
    let (_dir, layout) = hall_with(&token("secret-access", None, None));
    let path = layout.mcp_tokens_dir().join("linear.json");
    fs::chmod(&path, 0o644).unwrap();

    let failure = read(&layout, "linear").unwrap_err();

    assert_eq!(failure.code, "mcp_tokens.insecure_mode");
    assert!(failure.what.contains(path.as_str()));
    assert!(!format!("{failure:?}").contains("secret-access"));
}

#[test]
fn an_unparsable_file_fails_without_quoting_it() {
    let (_dir, layout) = hall();
    let path = layout.mcp_tokens_dir().join("linear.json");
    let text = r#"{"server_url":"u","token_endpoint":"t","client_id":"c","auth_mode":"none","access_token":"a","expires_at":"sekret"}"#;
    fs::write_sensitive_atomic(&path, text.as_bytes()).unwrap();

    let failure = read(&layout, "linear").unwrap_err();

    assert_eq!(failure.code, "mcp_tokens.unreadable");
    assert!(failure.what.contains(path.as_str()));
    assert!(!format!("{failure:?}").contains("sekret"));
}

#[test]
fn a_server_name_cannot_leave_the_token_directory() {
    let layout = Layout::at("/hall");

    for (name, file) in [
        ("../../mcp", "..%2F..%2Fmcp.json"),
        ("/etc/x", "%2Fetc%2Fx.json"),
        ("a\\b", "a%5Cb.json"),
        ("..", "...json"),
    ] {
        let path = server_file(&layout, name, "json");
        assert_eq!(path.parent(), Some(layout.mcp_tokens_dir().as_path()));
        assert_eq!(path.file_name(), Some(file));
    }
}

#[test]
fn remove_deletes_the_file_and_says_so() {
    let (_dir, layout) = hall_with(&token("a1", None, None));

    assert!(remove(&layout, "linear").unwrap());
    assert_eq!(read(&layout, "linear").unwrap(), None);
}

#[test]
fn remove_with_no_file_returns_false() {
    let (_dir, layout) = hall();

    assert!(!remove(&layout, "linear").unwrap());
}

// -- state ----------------------------------------------------------------

#[test]
fn no_token_is_missing() {
    assert_eq!(state(None, URL, NOW), CredentialState::Missing);
}

#[test]
fn an_unexpired_token_is_authenticated() {
    let stored = token("a1", None, Some(NOW + 1.0));

    assert_eq!(
        state(Some(&stored), URL, NOW),
        CredentialState::Authenticated
    );
}

#[test]
fn an_expired_token_with_a_refresh_token_is_authenticated() {
    let stored = token("a1", Some("r1"), Some(NOW - 1.0));

    assert_eq!(
        state(Some(&stored), URL, NOW),
        CredentialState::Authenticated
    );
}

#[test]
fn an_expired_token_without_a_refresh_token_is_expired() {
    let stored = token("a1", None, Some(NOW - 1.0));

    assert_eq!(state(Some(&stored), URL, NOW), CredentialState::Expired);
}

#[test]
fn a_token_with_no_expiry_is_authenticated() {
    let stored = token("a1", None, None);

    assert_eq!(
        state(Some(&stored), URL, NOW),
        CredentialState::Authenticated
    );
}

#[test]
fn a_token_issued_for_another_url_is_missing() {
    let stored = token("a1", Some("r1"), Some(NOW + 3600.0));

    assert_eq!(
        state(Some(&stored), OTHER_URL, NOW),
        CredentialState::Missing
    );
}

// -- usable_access_token --------------------------------------------------

#[test]
fn a_token_issued_for_another_url_is_neither_returned_nor_refreshed() {
    for expires_at in [NOW + 3600.0, NOW - 1.0] {
        let (_dir, layout) = hall_with(&token("a1", Some("r1"), Some(expires_at)));
        let before = file_bytes(&layout);

        let access = usable_access_token(&layout, "linear", OTHER_URL, None, NOW, &never).unwrap();

        assert_eq!(access, None);
        assert_eq!(file_bytes(&layout), before);
    }
}

#[test]
fn a_login_for_another_url_written_while_waiting_for_the_lock_is_not_used() {
    let (_dir, layout) = hall_with(&token("a1", Some("r1"), Some(NOW - 1.0)));
    let lock = fs::lock_exclusive(&server_file(&layout, "linear", "lock")).unwrap();

    let access = std::thread::scope(|scope| {
        let waiter =
            scope.spawn(|| usable_access_token(&layout, "linear", URL, None, NOW, &never).unwrap());
        std::thread::sleep(Duration::from_millis(200));
        let mut theirs = token("theirs", Some("r2"), Some(NOW + 3600.0));
        theirs.server_url = OTHER_URL.to_owned();
        store(&layout, "linear", &theirs).unwrap();
        drop(lock);
        waiter.join().unwrap()
    });

    assert_eq!(access, None);
}

#[test]
fn a_token_valid_for_60_more_seconds_is_returned_as_is() {
    let (_dir, layout) = hall_with(&token("a1", Some("r1"), Some(NOW + 60.0)));

    let access = usable_access_token(&layout, "linear", URL, None, NOW, &never).unwrap();

    assert_eq!(access.as_deref(), Some("a1"));
}

#[test]
fn a_token_with_no_expiry_is_returned_as_is() {
    let (_dir, layout) = hall_with(&token("a1", Some("r1"), None));

    let access = usable_access_token(&layout, "linear", URL, None, NOW, &never).unwrap();

    assert_eq!(access.as_deref(), Some("a1"));
}

#[test]
fn a_token_with_59_seconds_left_is_refreshed_and_stored() {
    let (_dir, layout) = hall_with(&token("a1", Some("r1"), Some(NOW + 59.0)));

    let access = usable_access_token(&layout, "linear", URL, None, NOW, &|_| {
        Ok(response(Some("r2")))
    })
    .unwrap();

    assert_eq!(access.as_deref(), Some("new"));
    assert_eq!(
        read(&layout, "linear").unwrap(),
        Some(token("new", Some("r2"), Some(NOW + 3600.0)))
    );
}

#[test]
fn an_expired_stored_token_is_refreshed_before_returning() {
    let stored = token("a1", Some("r1"), Some(NOW - 86_400.0));
    let (_dir, layout) = hall_with(&stored);

    let access = usable_access_token(&layout, "linear", URL, None, NOW, &|seen| {
        assert_eq!(seen, &stored);
        Ok(response(Some("r2")))
    })
    .unwrap();

    assert_eq!(access.as_deref(), Some("new"));
}

#[test]
fn a_rejected_token_is_refreshed_even_when_it_has_not_expired() {
    let (_dir, layout) = hall_with(&token("a1", Some("r1"), None));

    let access = usable_access_token(&layout, "linear", URL, Some("a1"), NOW, &|_| {
        Ok(response(Some("r2")))
    })
    .unwrap();

    assert_eq!(access.as_deref(), Some("new"));
}

#[test]
fn a_refresh_response_without_a_refresh_token_keeps_the_stored_one() {
    let (_dir, layout) = hall_with(&token("a1", Some("r1"), Some(NOW - 1.0)));

    usable_access_token(&layout, "linear", URL, None, NOW, &|_| Ok(response(None))).unwrap();

    assert_eq!(
        read(&layout, "linear").unwrap(),
        Some(token("new", Some("r1"), Some(NOW + 3600.0)))
    );
}

#[test]
fn a_refused_grant_drops_the_refresh_token_and_asks_for_a_login() {
    // A refresh due by expiry, and one due to a 401 on a token with time left.
    for (expires_at, rejected) in [(NOW - 1.0, None), (NOW + 3600.0, Some("a1"))] {
        let (_dir, layout) = hall_with(&token("a1", Some("r1"), Some(expires_at)));

        let access = usable_access_token(&layout, "linear", URL, rejected, NOW, &|_| {
            Err(Failure::failed(REFRESH_REJECTED, "invalid_grant"))
        })
        .unwrap();

        assert_eq!(access, None);
        let stored = read(&layout, "linear").unwrap().unwrap();
        assert_eq!(stored, token("a1", None, Some(0.0)));
        assert_eq!(state(Some(&stored), URL, NOW), CredentialState::Expired);
        let again = usable_access_token(&layout, "linear", URL, None, NOW, &never).unwrap();
        assert_eq!(again, None);
    }
}

#[test]
fn a_refresh_that_fails_otherwise_is_its_error_and_leaves_the_file() {
    // No answer, and an answer that is neither 400 nor 401.
    for code in ["oauth.refresh_tokens", "oauth.refresh_tokens_http"] {
        let (_dir, layout) = hall_with(&token("a1", Some("r1"), Some(NOW - 1.0)));
        let before = file_bytes(&layout);

        let failure = usable_access_token(&layout, "linear", URL, None, NOW, &|_| {
            Err(Failure::failed(code, "unreachable"))
        })
        .unwrap_err();

        assert_eq!(failure.code, code);
        assert_eq!(file_bytes(&layout), before);
        let stored = read(&layout, "linear").unwrap();
        assert_eq!(
            state(stored.as_ref(), URL, NOW),
            CredentialState::Authenticated
        );
    }
}

#[test]
fn an_expired_token_without_a_refresh_token_returns_none() {
    let (_dir, layout) = hall_with(&token("a1", None, Some(NOW - 1.0)));
    let before = file_bytes(&layout);

    let access = usable_access_token(&layout, "linear", URL, None, NOW, &never).unwrap();

    assert_eq!(access, None);
    assert_eq!(file_bytes(&layout), before);
}

#[test]
fn a_token_about_to_expire_without_a_refresh_token_is_still_returned() {
    let (_dir, layout) = hall_with(&token("a1", None, Some(NOW + 30.0)));

    let access = usable_access_token(&layout, "linear", URL, None, NOW, &never).unwrap();

    assert_eq!(access.as_deref(), Some("a1"));
}

#[test]
fn a_rejected_token_without_a_refresh_token_is_marked_expired() {
    for expires_at in [None, Some(NOW + 3600.0)] {
        let (_dir, layout) = hall_with(&token("a1", None, expires_at));

        let access = usable_access_token(&layout, "linear", URL, Some("a1"), NOW, &never).unwrap();

        assert_eq!(access, None);
        let stored = read(&layout, "linear").unwrap().unwrap();
        assert_eq!(stored, token("a1", None, Some(0.0)));
        assert_eq!(state(Some(&stored), URL, NOW), CredentialState::Expired);
    }
}

#[test]
fn a_login_written_during_a_refresh_is_not_overwritten_by_it() {
    let (_dir, layout) = hall_with(&token("a1", Some("r1"), Some(NOW - 1.0)));
    let refreshing = Barrier::new(2);

    std::thread::scope(|scope| {
        let refresher = scope.spawn(|| {
            usable_access_token(&layout, "linear", URL, None, NOW, &|_| {
                refreshing.wait();
                std::thread::sleep(Duration::from_millis(200));
                Ok(response(Some("r2")))
            })
            .unwrap()
        });
        refreshing.wait();
        let login = token("login", Some("r9"), Some(NOW + 3600.0));
        write(&layout, "linear", &login).unwrap();
        refresher.join().unwrap();
    });

    let stored = read(&layout, "linear").unwrap().unwrap();
    assert_eq!(stored.access_token, "login");
}

#[test]
fn a_token_removed_during_a_refresh_stays_removed() {
    let (_dir, layout) = hall_with(&token("a1", Some("r1"), Some(NOW - 1.0)));
    let refreshing = Barrier::new(2);

    std::thread::scope(|scope| {
        let refresher = scope.spawn(|| {
            usable_access_token(&layout, "linear", URL, None, NOW, &|_| {
                refreshing.wait();
                std::thread::sleep(Duration::from_millis(200));
                Ok(response(Some("r2")))
            })
            .unwrap()
        });
        refreshing.wait();
        assert!(remove(&layout, "linear").unwrap());
        refresher.join().unwrap();
    });

    assert_eq!(read(&layout, "linear").unwrap(), None);
}

#[test]
fn no_stored_token_returns_none_and_creates_nothing() {
    let (_dir, layout) = hall();

    let access = usable_access_token(&layout, "linear", URL, None, NOW, &never).unwrap();

    assert_eq!(access, None);
    assert!(!fs::exists(&layout.mcp_tokens_dir()).unwrap());
}

#[test]
fn a_token_written_while_waiting_for_the_lock_is_used_without_a_refresh() {
    let (_dir, layout) = hall_with(&token("a1", Some("r1"), Some(NOW - 1.0)));
    let lock = fs::lock_exclusive(&server_file(&layout, "linear", "lock")).unwrap();

    let access = std::thread::scope(|scope| {
        let waiter =
            scope.spawn(|| usable_access_token(&layout, "linear", URL, None, NOW, &never).unwrap());
        std::thread::sleep(Duration::from_millis(200));
        let theirs = token("theirs", Some("r2"), Some(NOW + 3600.0));
        // `store`, not `write`: this test already holds the server's lock.
        store(&layout, "linear", &theirs).unwrap();
        drop(lock);
        waiter.join().unwrap()
    });

    assert_eq!(access.as_deref(), Some("theirs"));
}

#[test]
fn two_callers_on_an_expired_token_refresh_it_once() {
    let (_dir, layout) = hall_with(&token("a1", Some("r1"), Some(NOW - 1.0)));
    let refreshes = AtomicUsize::new(0);
    let start = Barrier::new(2);
    let call = || {
        start.wait();
        usable_access_token(&layout, "linear", URL, None, NOW, &|_| {
            refreshes.fetch_add(1, Ordering::SeqCst);
            std::thread::sleep(Duration::from_millis(200));
            Ok(response(Some("r2")))
        })
        .unwrap()
    };

    let (first, second) = std::thread::scope(|scope| {
        let other = scope.spawn(call);
        (call(), other.join().unwrap())
    });

    assert_eq!(refreshes.load(Ordering::SeqCst), 1);
    assert_eq!(first.as_deref(), Some("new"));
    assert_eq!(second.as_deref(), Some("new"));
}

#[test]
fn account_labels_are_short_plain_aliases() {
    assert!(validate_account_label("work-1_A").is_ok());
    assert!(validate_account_label(&"a".repeat(32)).is_ok());
    for bad in ["", "has space", "a@b.com", "ü", &"a".repeat(33)] {
        assert!(validate_account_label(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn account_labels_that_look_like_secrets_are_refused() {
    let failure = validate_account_label("ghp_abcdefghijklmnopqrstuvwxyz0123456789").unwrap_err();
    assert!(!failure.what.contains("ghp_"));
}

#[test]
fn a_legacy_token_file_without_the_new_fields_still_parses() {
    let mut value = serde_json::to_value(token("at", None, None)).unwrap();
    let object = value.as_object_mut().unwrap();
    object.remove("account_label");
    object.remove("login_id");
    let parsed: McpToken = serde_json::from_value(value).unwrap();
    assert_eq!(parsed.account_label, None);
    assert_eq!(parsed.login_id, None);
}

#[test]
fn a_refresh_keeps_the_label_and_login_id() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    let mut stored = token("old", Some("r"), Some(NOW - 10.0));
    stored.account_label = Some("work".to_owned());
    let login_id = LoginId::generate();
    stored.login_id = Some(login_id.clone());
    write(&layout, "linear", &stored).unwrap();
    usable_access_token(&layout, "linear", URL, None, NOW, &|_| {
        Ok(response(Some("r2")))
    })
    .unwrap();
    let after = read(&layout, "linear").unwrap().unwrap();
    assert_eq!(after.access_token, "new");
    assert_eq!(after.account_label.as_deref(), Some("work"));
    assert_eq!(after.login_id, Some(login_id));
}

#[test]
fn login_ids_are_new_every_time() {
    assert_ne!(LoginId::generate(), LoginId::generate());
}

#[test]
fn debug_hides_secrets_and_shows_the_label_and_login_id() {
    let mut stored = token("at-secret", Some("rt-secret"), None);
    stored.account_label = Some("work".to_owned());
    stored.login_id = Some(LoginId::generate());
    let shown = format!("{stored:?}");
    assert!(shown.contains("work"));
    assert!(shown.contains("login_id"));
    assert!(!shown.contains("at-secret"));
    assert!(!shown.contains("rt-secret"));
}
