//! `session start` reports a T3 session as opened only after T3 confirms.

use camino::{Utf8Path, Utf8PathBuf};

use super::support::{home, isolated_ivar, one_repo_hall, run_ok};
use crate::common::hall_root;

fn fake_t3(root: &Utf8Path, thread_ok: bool) -> Utf8PathBuf {
    // `root` is `<per-test tempdir>/hall`, so its parent is unique to this test.
    let dir = root.parent().unwrap().join(format!("fake-t3-{thread_ok}"));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t3");
    let thread = if thread_ok {
        "echo thread-id"
    } else {
        "echo 'ThreadStartFailedError: fake' >&2; exit 1"
    };
    let script = format!(
        "#!/bin/sh\ncase \"$1\" in\n  --version) echo 't3 v0.1.0' ;;\n  app) echo opened ;;\n  thread) {thread} ;;\n  *) exit 2 ;;\nesac\n"
    );
    crate::common::write_executable(&path, &script);
    path
}

fn start(root: &Utf8Path, t3: &Utf8Path, extra: &[&str]) -> serde_json::Value {
    let output = isolated_ivar(&home(root))
        .current_dir(root)
        .env("T3CODE_CLI_PATH", t3)
        .args(["session", "start", "checkout", "--provider", "t3"])
        .args(extra)
        .arg("--json")
        .output()
        .unwrap();
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|e| panic!("no JSON ({e}): {}", String::from_utf8_lossy(&output.stderr)))
}

fn t3_hall(root: &Utf8Path) {
    one_repo_hall(root);
    let manifest = root.join("ivar.json");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        text.replace(
            r#""available":["claude-code"]"#,
            r#""available":["claude-code","t3"]"#,
        ),
    )
    .unwrap();
    run_ok(root, &["feature", "create", "checkout"]);
}

fn has_warning(body: &serde_json::Value, code: &str) -> bool {
    body["warnings"]
        .as_array()
        .is_some_and(|all| all.iter().any(|w| w["code"] == code))
}

#[test]
fn t3_open_failure_is_not_reported_as_opened() {
    let (_guard, root) = hall_root();
    t3_hall(&root);
    let t3 = fake_t3(&root, false);

    let body = start(&root, &t3, &[]);

    assert!(body.get("opened_in_host").is_none(), "{body}");
    assert!(has_warning(&body, "session.t3_open_failed"), "{body}");
    assert!(Utf8Path::new(body["view_dir"].as_str().unwrap()).exists());
}

#[test]
fn t3_open_success_is_reported_as_opened() {
    let (_guard, root) = hall_root();
    t3_hall(&root);
    let t3 = fake_t3(&root, true);

    let body = start(&root, &t3, &[]);

    assert_eq!(body["opened_in_host"], true, "{body}");
    assert!(!has_warning(&body, "session.t3_open_failed"), "{body}");
}

#[test]
fn t3_detached_start_does_not_try_to_open() {
    let (_guard, root) = hall_root();
    t3_hall(&root);
    let t3 = fake_t3(&root, false);

    let body = start(&root, &t3, &["--detached"]);

    assert!(body.get("opened_in_host").is_none(), "{body}");
    assert!(!has_warning(&body, "session.t3_open_failed"), "{body}");
}

#[test]
fn t3_connect_from_inside_a_thread_prints_the_binding_and_opens_none() {
    let (_guard, root) = hall_root();
    t3_hall(&root);
    // A `t3` that fails to start a thread, so an attempt would be reported.
    let t3 = fake_t3(&root, false);
    let body = start(&root, &t3, &["--detached"]);
    let id = body["session_id"].as_str().unwrap();

    let output = isolated_ivar(&home(&root))
        .current_dir(&root)
        .env("T3CODE_CLI_PATH", &t3)
        .env("T3CODE_THREAD_ID", "6f1d9e64-0d1a-4f2b-9a5c-2b7e1d4c8a33")
        .args(["session", "connect", id])
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert!(
        stdout.contains(&format!("export IVAR_SESSION_ID={id}")),
        "{stdout}{stderr}"
    );
    assert!(output.status.success(), "{stdout}{stderr}");
    assert!(stderr.contains("no thread was opened"), "{stderr}");
    assert!(!stderr.contains("ThreadStartFailedError"), "{stderr}");
}
