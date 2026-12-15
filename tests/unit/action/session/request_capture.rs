//! Unit tests for `crate::action::session::request_capture`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stderr,
    clippy::indexing_slicing
)]

use super::*;
use crate::infra::fs;
use crate::test_support::utf8_temp_dir;

fn layout_with(local: Option<&str>) -> (tempfile::TempDir, Layout) {
    let (guard, root) = utf8_temp_dir();
    fs::ensure_dir(&root.join(".ivar")).unwrap();
    let layout = Layout::at(root);
    if let Some(text) = local {
        fs::write_atomic(&layout.local_overlay(), text.as_bytes()).unwrap();
    }
    (guard, layout)
}

const ON: &str = r#"{"context":{"capture":{"enabled":true}}}"#;

#[test]
fn capture_is_off_unless_local_json_or_the_flag_turns_it_on() {
    let (_guard, layout) = layout_with(None);
    assert!(
        resolve(&layout, Provider::ClaudeCode, false)
            .unwrap()
            .upstream
            .is_none()
    );
    assert!(matches!(
        resolve(&layout, Provider::ClaudeCode, true)
            .unwrap()
            .upstream,
        Some(Upstream::Anthropic)
    ));
    let (_guard, layout) = layout_with(Some(ON));
    assert!(matches!(
        resolve(&layout, Provider::ClaudeCode, false)
            .unwrap()
            .upstream,
        Some(Upstream::Anthropic)
    ));
}

#[test]
fn codex_upstream_comes_from_local_json_and_defaults_to_chatgpt() {
    let (_guard, layout) = layout_with(Some(ON));
    assert!(matches!(
        resolve(&layout, Provider::Codex, false).unwrap().upstream,
        Some(Upstream::CodexChatGpt)
    ));
    let (_guard, layout) = layout_with(Some(
        r#"{"context":{"capture":{"enabled":true,"codex_upstream":"api"}}}"#,
    ));
    assert!(matches!(
        resolve(&layout, Provider::Codex, false).unwrap().upstream,
        Some(Upstream::CodexApi)
    ));
    // The flag alone never picks the upstream either.
    let (_guard, layout) = layout_with(Some(r#"{"context":{"capture":{"codex_upstream":"api"}}}"#));
    assert!(matches!(
        resolve(&layout, Provider::Codex, true).unwrap().upstream,
        Some(Upstream::CodexApi)
    ));
}

#[test]
fn an_unsupported_provider_refuses_the_flag_and_ignores_local_json_with_a_warning() {
    let (_guard, layout) = layout_with(Some(ON));
    for provider in [Provider::OpenCode, Provider::Omp, Provider::T3] {
        let failure = resolve(&layout, provider, true).unwrap_err();
        assert_eq!(failure.code, "session.capture_unsupported");
        let decision = resolve(&layout, provider, false).unwrap();
        assert!(decision.upstream.is_none());
        assert_eq!(decision.warnings.len(), 1);
        assert_eq!(decision.warnings[0].code, "session.capture_ignored");
    }
    let (_guard, layout) = layout_with(None);
    assert!(
        resolve(&layout, Provider::Omp, false)
            .unwrap()
            .warnings
            .is_empty()
    );
}

#[test]
fn a_tampered_record_reads_as_false_with_a_warning() {
    let (_guard, root) = utf8_temp_dir();
    let state = |text: &str| fs::write_atomic(&root.join("state.json"), text.as_bytes()).unwrap();
    state(r#"{"capture_requested":true}"#);
    assert!(matches!(recorded_request(&root), (true, None)));
    state(r#"{"provider":"codex"}"#);
    assert!(matches!(recorded_request(&root), (false, None)));
    for tampered in [r#""yes""#, "1", "null", "{}"] {
        state(&format!(r#"{{"capture_requested":{tampered}}}"#));
        let (requested, warning) = recorded_request(&root);
        assert!(!requested, "{tampered}");
        assert_eq!(warning.unwrap().code, "session.capture_record_unreadable");
    }
}

#[test]
fn an_existing_base_url_refuses_capture_and_is_never_overridden() {
    let (_guard, layout) = layout_with(None);
    let view = layout.root().join("view");
    for (provider, file, text) in [
        (
            Provider::ClaudeCode,
            ".claude/settings.json",
            r#"{"env":{"ANTHROPIC_BASE_URL":"https://gateway.example"}}"#,
        ),
        (
            Provider::ClaudeCode,
            ".claude/settings.local.json",
            r#"{"env":{"ANTHROPIC_BASE_URL":"https://gateway.example"}}"#,
        ),
        (
            Provider::Codex,
            ".codex/config.toml",
            "model = \"x\"\nopenai_base_url = \"https://gateway.example\"\n",
        ),
    ] {
        let path = view.join(file);
        fs::ensure_dir(path.parent().unwrap()).unwrap();
        fs::write_atomic(&path, text.as_bytes()).unwrap();
        let failure = ensure_no_gateway(&layout, provider, Some(&view), &[]).unwrap_err();
        assert_eq!(failure.code, "session.capture_gateway_present", "{file}");
        std::fs::remove_file(&path).unwrap();
    }
    let args = ["-c".to_owned(), "openai_base_url='x'".to_owned()];
    assert!(ensure_no_gateway(&layout, Provider::Codex, Some(&view), &args).is_err());
}

#[test]
fn a_settings_file_without_a_base_url_does_not_refuse() {
    let (_guard, layout) = layout_with(None);
    let view = layout.root().join("view");
    fs::ensure_dir(&view.join(".claude")).unwrap();
    fs::write_atomic(
        &view.join(".claude/settings.json"),
        br#"{"env":{"OTHER":"1"},"enabledMcpjsonServers":[]}"#,
    )
    .unwrap();
    fs::ensure_dir(&view.join(".codex")).unwrap();
    fs::write_atomic(&view.join(".codex/config.toml"), b"model = \"x\"\n").unwrap();
    // The user's own config could still hold one on a developer machine, so
    // only the view dir's files are asserted on.
    for (provider, file) in [
        (Provider::ClaudeCode, ".claude/settings.json"),
        (Provider::Codex, ".codex/config.toml"),
    ] {
        let found = ensure_no_gateway(&layout, provider, Some(&view), &[])
            .err()
            .map(|failure| failure.what);
        assert!(
            found.is_none_or(|what| !what.contains(file)),
            "{provider:?}"
        );
    }
}

#[test]
fn the_token_is_long_unique_url_safe_text_that_only_the_base_url_carries() {
    let (_guard, layout) = layout_with(None);
    let session = SessionId::new("6f0c9d5f-0000-4000-8000-000000000000").unwrap();
    let a = Launch::prepare(&layout, &session, Upstream::Anthropic).unwrap();
    let b = Launch::prepare(&layout, &session, Upstream::Anthropic).unwrap();
    for launch in [&a, &b] {
        let url = launch.base_url();
        let rest = url.strip_prefix("http://127.0.0.1:").unwrap();
        let (port, token) = rest.split_once('/').unwrap();
        assert!(port.parse::<u16>().is_ok());
        assert!(token.len() >= 32 && token.bytes().all(|b| b.is_ascii_alphanumeric()));
        assert!(!notice(launch.dir()).contains(token));
    }
    // A new port and a new token on every launch.
    assert_ne!(a.base_url(), b.base_url());
    assert_ne!(a.bound.local_addr(), b.bound.local_addr());
    assert!(layout.captures_dir().join(session.as_str()).is_dir());
}

#[test]
fn the_notice_names_the_directory() {
    let line = notice(Utf8Path::new("/hall/.ivar/context/captures/abc"));
    assert!(line.contains("/hall/.ivar/context/captures/abc"));
    assert!(!line.contains("http"));
}

#[test]
fn only_claude_code_and_codex_support_capture() {
    for provider in Provider::SELECTABLE {
        // T3 is captured by the hall proxy of `ivar context capture`, not by a
        // session ivar launches.
        if provider == Provider::T3 {
            continue;
        }
        let declared = crate::domain::capability::provider_support(provider)
            .context
            .request_capture
            .state;
        assert_eq!(
            supports(provider),
            declared != crate::domain::capability::ContextState::Unsupported,
            "{provider:?}"
        );
    }
}

/// A capture is written by the proxy while the Landlock write sandbox is
/// enforced, with the capture directory as the one extra write root.
#[test]
#[cfg(target_os = "linux")]
fn a_capture_is_written_while_the_sandbox_is_enforced() {
    use std::io::{Read, Write};

    use crate::action::session::sandbox::{Sandbox, SandboxStatus};
    use crate::infra::capture_proxy::{Proxy, TEST_TOKEN};
    use crate::test_support::{accept_loopback, canonical_temp_dir};

    if !crate::action::session::sandbox::landlock_available() {
        eprintln!("skipped: Landlock is unavailable on this kernel");
        return;
    }
    let (_hall, root) = canonical_temp_dir();
    let layout = Layout::at(root.clone());
    let session = SessionId::new("6f0c9d5f-0000-4000-8000-000000000001").unwrap();
    let dir = layout.captures_dir().join(session.as_str());
    let outside = root.join("outside");
    fs::ensure_dir(&outside).unwrap();
    let upstream = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let upstream_addr = upstream.local_addr().unwrap();

    // Landlock binds the calling thread and the threads it spawns afterwards,
    // so the whole launch runs on a throwaway thread.
    let worker = {
        let layout = layout.clone();
        let session = session.clone();
        let dir = dir.clone();
        let outside = outside.clone();
        std::thread::spawn(move || {
            crate::store::captures::create_session_dir(&layout, &session).unwrap();
            let status = Sandbox::from_roots(Vec::new())
                .with_write_root(&dir)
                .apply()
                .unwrap();
            if status != SandboxStatus::Enforced {
                return Err(status);
            }
            assert!(std::fs::write(outside.join("x"), b"x").is_err());
            let proxy = Proxy::start_test(Upstream::Anthropic, upstream_addr, {
                let layout = layout.clone();
                let session = session.clone();
                move |exchange| crate::store::captures::write_exchange(&layout, &session, &exchange)
            })
            .unwrap();
            let mut client = std::net::TcpStream::connect(proxy.local_addr()).unwrap();
            write!(
                client,
                "POST /{TEST_TOKEN}/v1/messages HTTP/1.1\r\nHost: localhost\r\nContent-Length: 2\r\n\r\n{{}}"
            )
            .unwrap();
            let mut server = accept_loopback(&upstream);
            let mut seen = [0_u8; 1024];
            let _ = server.read(&mut seen).unwrap();
            server
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
                .unwrap();
            let mut response = String::new();
            client.read_to_string(&mut response).unwrap();
            drop(proxy);
            Ok(())
        })
    };
    match worker.join().unwrap() {
        Err(status) => eprintln!("skipped: the sandbox is not enforced: {status:?}"),
        Ok(()) => {
            let files = crate::store::captures::list_files(&layout, &session).unwrap();
            assert_eq!(files.len(), 3, "{files:?}");
            for file in files {
                let text = std::fs::read_to_string(&file).unwrap();
                assert!(!text.contains(TEST_TOKEN), "{file:?}");
            }
        }
    }
}

#[test]
fn connect_warns_only_when_the_session_it_binds_has_capture_on() {
    let (_guard, layout) = layout_with(None);
    let view = layout.root().join("view");
    fs::ensure_dir(&view).unwrap();
    let session = crate::domain::session::SessionRef {
        id: SessionId::new("6f0c9d5f-0000-4000-8000-000000000002").unwrap(),
        feature: None,
        view_dir: view.clone(),
        state: None,
    };
    let warn = |provider| connect_warning(&layout, provider, &session);
    assert!(warn(Provider::ClaudeCode).is_none());
    fs::write_atomic(&view.join("state.json"), br#"{"capture_requested":true}"#).unwrap();
    let warning = warn(Provider::ClaudeCode).unwrap();
    assert_eq!(warning.code, "session.capture_not_launched");
    assert!(warning.what.contains("ivar session sandbox"));
    assert!(!warning.what.contains("http"));
    fs::write_atomic(&layout.local_overlay(), ON.as_bytes()).unwrap();
    fs::write_atomic(&view.join("state.json"), b"{}").unwrap();
    assert!(warn(Provider::Codex).is_some());
    assert!(warn(Provider::OpenCode).is_none());
}
