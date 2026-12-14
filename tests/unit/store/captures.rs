#![allow(clippy::unwrap_used)]

use std::os::unix::fs::symlink;
use std::process::Command;

use super::*;
use crate::test_support::{accept_loopback, canonical_temp_dir};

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

#[test]
fn deletion_stays_with_the_enumerated_tree_after_an_ancestor_is_replaced() {
    let (_hall, root) = canonical_temp_dir();
    let (_target, target) = canonical_temp_dir();
    let layout = Layout::at(root);
    let id = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap();
    let session = create_session_dir(&layout, &id).unwrap();
    fs::create_dir(session.join("nested")).unwrap();
    symlink(&target, session.join("nested/link")).unwrap();
    let replacement = target.join("captures").join(id.as_str()).join("keep.md");
    fs::create_dir_all(replacement.parent().unwrap()).unwrap();
    fs::write(&replacement, "outside the capture tree").unwrap();

    let sessions = CaptureSessions::open(&layout).unwrap().unwrap();
    let context = layout.ivar_dir().join("context");
    let parked = layout.ivar_dir().join("parked");
    fs::rename(&context, &parked).unwrap();
    symlink(&target, &context).unwrap();

    let result = delete(sessions, |_, _| Ok(true));
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    assert_eq!(result.deleted, 1);
    assert!(!parked.join("captures").join(id.as_str()).exists());
    assert!(replacement.is_file());
}

#[test]
fn anthropic_and_openai_generation_captures_are_readable_and_private() {
    use std::io::{BufRead, BufReader, Read};
    use std::net::{Ipv4Addr, TcpListener, TcpStream};
    use std::time::Duration;

    use crate::infra::capture_proxy::{Proxy, Upstream};

    for (upstream, path, expected_path, body) in [
        (
            Upstream::Anthropic,
            "/v1/messages",
            "/v1/messages",
            r#"{"system":"system text","messages":[{"role":"user","content":"message text"}],"tools":[{"name":"tool text"}]}"#,
        ),
        (
            Upstream::CodexApi,
            "/responses",
            "/v1/responses",
            r#"{"instructions":"system text","input":"message text","tools":[{"name":"tool text"}]}"#,
        ),
    ] {
        let (_hall, root) = canonical_temp_dir();
        let layout = Layout::at(root);
        let session = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let proxy = Proxy::start_test(upstream, address, {
            let layout = layout.clone();
            let session = session.clone();
            move |exchange| write_exchange(&layout, &session, &exchange)
        })
        .unwrap();
        let mut client = TcpStream::connect(proxy.local_addr()).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write!(client, "POST /test-token{path}?%61pi_key=query-secret&keep=yes HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer authorization-secret\r\nX-Api-Key: anthropic-secret\r\nApi-Key: openai-secret\r\nCookie: cookie-secret\r\nChatgpt-Account-Id: account-secret\r\nX-Session-Token: other-secret\r\nX-Test: public-value\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();

        let mut server = accept_loopback(&listener);
        let mut reader = BufReader::new(&mut server);
        let mut headers = String::new();
        loop {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            headers.push_str(&line);
        }
        assert!(headers.starts_with(&format!(
            "POST {expected_path}?%61pi_key=query-secret&keep=yes HTTP/1.1\r\n"
        )));
        for value in ["authorization-secret", "anthropic-secret", "openai-secret"] {
            assert!(headers.contains(value));
        }
        let mut request_bytes = vec![0; body.len()];
        reader.read_exact(&mut request_bytes).unwrap();
        assert_eq!(request_bytes, body.as_bytes());
        server.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\nSet-Cookie: response-secret\r\n\r\nresponse text").unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(response.ends_with("response text"));

        let files = list_files(&layout, &session).unwrap();
        assert_eq!(files.len(), 3);
        let mut bases = HashSet::new();
        for file in files {
            let name = file.file_name().unwrap().to_str().unwrap();
            let (base, suffix) = [".request.json", ".response.txt", ".md"]
                .into_iter()
                .find_map(|suffix| name.strip_suffix(suffix).map(|base| (base, suffix)))
                .unwrap();
            assert!(base.ends_with("Z-0000"));
            assert_eq!(base.len(), "20261212T203011.123Z-0000".len());
            bases.insert(base.to_owned());
            assert_eq!(
                fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
            let content = fs::read_to_string(file).unwrap();
            assert!(!content.contains("-secret"));
            assert!(!content.contains("test-token"));
            assert!(!content.contains("public-value"));
            match suffix {
                ".md" => {
                    for tag in ["request", "system-prompt", "tools", "messages", "response"] {
                        assert!(content.contains(&format!("<{tag}>")));
                        assert!(content.contains(&format!("</{tag}>")));
                    }
                    for text in ["system text", "message text", "tool text", "response text"] {
                        assert!(content.contains(text));
                    }
                    assert!(content.starts_with("```json\n"));
                }
                ".request.json" => {
                    let json: serde_json::Value = serde_json::from_str(&content).unwrap();
                    assert_eq!(
                        json,
                        serde_json::json!({
                            "meta": {
                                "schema_version": 1,
                                "provider": upstream.provider(),
                                "upstream": upstream.base(),
                                "ivar_session_id": session.as_str(),
                                "method": "POST",
                                "path": format!("{path}?%61pi_key=REDACTED&keep=yes"),
                                "complete": true,
                                "status": 200,
                                "header_names": ["content-length", "host", "x-test"]
                            },
                            "decoded": true,
                            "body": serde_json::from_str::<serde_json::Value>(body).unwrap(),
                            "body_text": null,
                            "encoding": null
                        })
                    );
                }
                _ => assert_eq!(content, "response text"),
            }
        }
        assert_eq!(bases.len(), 1);
    }
}

#[test]
fn capture_rollback_uses_the_original_session_directory() {
    let (_hall, root) = canonical_temp_dir();
    let layout = Layout::at(root);
    let id = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap();
    let dir = open_session_dir(&layout, &id).unwrap();
    let path = layout.captures_dir().join(id.as_str());
    let moved = layout.captures_dir().join("moved");
    fs::write(path.join("collision.json"), b"existing").unwrap();

    let files = std::iter::once(("response.txt".into(), b"original".as_slice())).chain(
        std::iter::once_with(|| {
            fs::rename(&path, &moved).unwrap();
            create_session_dir(&layout, &id).unwrap();
            fs::write(path.join("response.txt"), b"replacement").unwrap();
            ("collision.json".into(), b"duplicate".as_slice())
        }),
    );
    let error = write_capture_files(&dir, files).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
    assert!(!moved.join("response.txt").exists());
    assert_eq!(fs::read(moved.join("collision.json")).unwrap(), b"existing");
    assert_eq!(fs::read(path.join("response.txt")).unwrap(), b"replacement");
}
