//! Preference notices through the compiled binary and each harness's payload.

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::{Value, json};

use super::support::{home, isolated_ivar, run_ok};
use crate::common::{git, hall_root};

const PAGE: &str = "docs/memory/preference/plan.md";

fn write(root: &Utf8Path, body: &str) {
    let path = root.join(PAGE);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, format!("---\ntitle: Plan\n---\n{body}\n")).unwrap();
}

fn run(root: &Utf8Path, args: &[&str], payload: &Value) -> String {
    run_with_remote(root, args, payload, false)
}

fn run_with_remote(root: &Utf8Path, args: &[&str], payload: &Value, enabled: bool) -> String {
    let mut command = isolated_ivar(&home(root));
    command.env_remove("IVAR_REMOTE_PREFERENCES");
    if enabled {
        command.env("IVAR_REMOTE_PREFERENCES", "1");
    }
    let output = command
        .current_dir(root)
        .args(args)
        .write_stdin(format!("{payload}\n"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn payloads(provider: &str, root: &Utf8Path) -> (Option<Value>, Value) {
    let input = json!({"command": "ls"});
    match provider {
        "claude-code" | "codex" => (
            Some(json!({"hook_event_name": "SessionStart", "session_id": "s1", "cwd": root})),
            json!({"session_id": "s1", "tool_name": "Bash", "tool_input": input, "cwd": root}),
        ),
        "omp" => (
            Some(json!({"cwd": root, "session": "s1", "agent": "main"})),
            json!({"tool": "bash", "args": input, "cwd": root, "session": "s1", "agent": "main"}),
        ),
        _ => (
            None,
            json!({"tool": "bash", "args": input, "cwd": root, "agent": "s1"}),
        ),
    }
}

#[test]
fn every_harness_is_told_once_of_a_change_made_after_the_start() {
    for provider in ["claude-code", "codex", "omp", "opencode"] {
        let (_guard, root) = hall_root();
        run_ok(&root, &["init"]);
        write(&root, "Plan first.");
        let (start, call) = payloads(provider, &root);
        let guard = || run(&root, &["guard", "--provider", provider], &call);
        match start {
            Some(start) => {
                let brief = run(&root, &["memory", "brief", "--provider", provider], &start);
                assert!(brief.contains("Plan (shared): Plan first."), "{brief}");
            }
            None => assert!(!guard().contains("Plan")),
        }
        assert!(!guard().contains("Plan"), "{provider}: nothing changed yet");
        write(&root, "Plan in issues.");
        if provider == "opencode" {
            assert!(!guard().contains("Plan"));
            let preview = opencode_notice(&root, &call);
            assert!(
                preview["text"]
                    .as_str()
                    .unwrap()
                    .ends_with("changed: Plan (shared): Plan in issues."),
                "{preview}"
            );
            // The first result could not carry the notice, so skip its acknowledgment.
            assert!(!guard().contains("Plan"));
            let retry = opencode_notice(&root, &call);
            assert_eq!(retry, preview);

            let mut ack = call.clone();
            ack["ack"] = retry["snapshot"].clone();
            assert!(run(&root, OPENCODE_NOTICE, &ack).trim().is_empty());
            assert!(run(&root, OPENCODE_NOTICE, &call).trim().is_empty());
            continue;
        }
        assert!(
            guard().contains("changed: Plan (shared): Plan in issues."),
            "{provider}"
        );
        assert!(!guard().contains("Plan"), "{provider}: told twice");
    }
}

#[test]
fn the_agent_that_edits_a_page_is_not_told_and_a_denied_call_says_nothing() {
    let (_guard, root) = hall_root();
    run_ok(&root, &["init"]);
    write(&root, "Plan first.");
    let call = |tool: &str, input: Value| {
        run(
            &root,
            &["guard", "--provider", "claude-code"],
            &json!({"session_id": "s1", "tool_name": tool, "tool_input": input, "cwd": root}),
        )
    };
    let check = || call("Bash", json!({"command": "ls"}));
    check();
    call(
        "mcp__acme-ivar__memory_write_page",
        json!({"kind": "preference", "title": "Plan", "visibility": "shared", "replace": true}),
    );
    write(&root, "Plan in issues.");
    assert!(!check().contains("Plan"));
    call("Edit", json!({"file_path": root.join(PAGE)}));
    write(&root, "Plan in documents.");
    assert!(!check().contains("Plan"));
    call("mcp__acme-ivar__memory_patch_page", json!({"path": PAGE}));
    write(&root, "Plan in the brief.");
    assert!(!check().contains("Plan"));
    call("mcp__acme-ivar__memory_delete_page", json!({"path": PAGE}));
    std::fs::remove_file(root.join(PAGE)).unwrap();
    assert!(!check().contains("removed:"));

    write(&root, "Changed by someone else.");
    let denied = call(
        "Write",
        json!({"file_path": root.join(".ivar/repos/x/main/a.rs"), "content": "x"}),
    );
    assert!(denied.contains("deny"), "{denied}");
    assert!(!denied.contains("Changed by"), "{denied}");
    assert!(call("Bash", json!({"command": "ls"})).contains("Changed by someone else."));
}

const REMOTE_NOTICE: &str =
    "on the remote, not on this machine yet: changed: Plan (shared): Plan in issues.";

fn remote_hall(root: &Utf8Path) {
    let parent = root.parent().unwrap();
    let remote = parent.join("remote.git");
    git(
        parent,
        &[
            "init",
            "--bare",
            "--initial-branch",
            "main",
            remote.as_str(),
        ],
    );
    run_ok(root, &["init", ".", "--git"]);
    write(root, "Plan first.");
    git(root, &["add", "-A"]);
    git(root, &["commit", "-m", "first"]);
    git(root, &["remote", "add", "origin", remote.as_str()]);
    git(root, &["push", "-u", "origin", "HEAD:main"]);
    let other = parent.join("other");
    git(parent, &["clone", "-q", remote.as_str(), other.as_str()]);
    write(&other, "Plan in issues.");
    git(&other, &["commit", "-am", "change"]);
    git(&other, &["push", "origin", "main"]);
}

fn wait_for_remote_cache(root: &Utf8Path) {
    let state = root.join(".ivar/context/preferences");
    for _ in 0..200 {
        if state.join("incoming.json").exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!(
        "no remote cache: {}",
        std::fs::read_to_string(state.join("fetch.log")).unwrap_or_default()
    );
}

#[test]
fn a_colleagues_push_reaches_an_open_chat_before_any_pull() {
    let (_guard, root) = hall_root();
    remote_hall(&root);
    let (_, call) = payloads("claude-code", &root);
    let args = &["guard", "--provider", "claude-code"];
    run(&root, args, &call);
    assert!(!root.join(".ivar/context/preferences/fetch.stamp").exists());
    let guard = || run_with_remote(&root, args, &call, true);
    assert!(
        !guard().contains("Plan"),
        "the first call only starts the look"
    );
    wait_for_remote_cache(&root);

    assert!(guard().contains(REMOTE_NOTICE));
    assert!(!guard().contains("Plan"), "told twice");
    assert!(
        std::fs::read_to_string(root.join(PAGE))
            .unwrap()
            .contains("Plan first.")
    );
}

#[test]
fn opencode_repeats_remote_previews_until_acknowledged_and_stays_quiet_after_pull() {
    let (_guard, root) = hall_root();
    remote_hall(&root);
    let (_, call) = payloads("opencode", &root);
    assert!(
        !run_with_remote(&root, &["guard", "--provider", "opencode"], &call, true).contains("Plan")
    );
    wait_for_remote_cache(&root);

    let preview = opencode_notice(&root, &call);
    assert!(preview["text"].as_str().unwrap().contains(REMOTE_NOTICE));
    assert_eq!(opencode_notice(&root, &call), preview);
    let mut ack = call.clone();
    ack["ack"] = preview["snapshot"].clone();
    assert!(run(&root, OPENCODE_NOTICE, &ack).trim().is_empty());
    assert!(run(&root, OPENCODE_NOTICE, &call).trim().is_empty());

    git(&root, &["pull", "-q", "--rebase"]);
    assert!(run(&root, OPENCODE_NOTICE, &call).trim().is_empty());
}

const OPENCODE_NOTICE: &[&str] = &["guard", "--provider", "opencode", "--preference-notice"];

fn opencode_notice(root: &Utf8Path, call: &Value) -> Value {
    let notice = run(root, OPENCODE_NOTICE, call);
    serde_json::from_str(&notice).unwrap_or_else(|error| panic!("{error}: {notice}"))
}

#[test]
fn opencode_suppresses_only_the_version_in_a_completed_write_receipt() {
    let (_guard, root) = hall_root();
    run_ok(&root, &["init"]);
    write(&root, "Plan first.");
    let manifest_path = root.join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest["auto_commit"] = json!(false);
    std::fs::write(manifest_path, manifest.to_string()).unwrap();

    let args = json!({
        "kind": "preference", "title": "Plan", "visibility": "shared",
        "replace": true, "body": "Plan in issues."
    });
    let mut call = json!({
        "tool": "acme-ivar_memory_write_page", "args": args, "cwd": root, "agent": "s1"
    });
    run(&root, &["guard", "--provider", "opencode"], &call);
    let response = run(
        &root,
        &["graph", "mcp"],
        &json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": {"name": "memory_write_page", "arguments": args}
        }),
    );
    let response: Value = serde_json::from_str(&response).unwrap();
    assert_ne!(response["result"]["isError"], true, "{response}");
    call["result"] = response["result"]["content"][0]["text"].clone();

    let own = opencode_notice(&root, &call);
    assert_eq!(own["text"], Value::Null);
    assert!(own["snapshot"].is_object(), "{own}");

    let mut ack = call.clone();
    ack["ack"] = own["snapshot"].clone();
    assert!(run(&root, OPENCODE_NOTICE, &ack).trim().is_empty());
    assert!(run(&root, OPENCODE_NOTICE, &call).trim().is_empty());

    write(&root, "Plan in documents.");
    let external = opencode_notice(&root, &call);
    assert!(
        external["text"]
            .as_str()
            .unwrap()
            .ends_with("changed: Plan (shared): Plan in documents."),
        "{external}"
    );
}

#[test]
fn an_ivar_session_keeps_notice_state_in_its_view() {
    let (_guard, root) = hall_root();
    run_ok(&root, &["init"]);
    run_ok(&root, &["feature", "create", "preferences"]);
    let session = run_ok(
        &root,
        &[
            "session",
            "start",
            "preferences",
            "--detached",
            "--provider",
            "claude-code",
        ],
    );
    let view = Utf8PathBuf::from(session["view_dir"].as_str().unwrap());
    let (start, call) = payloads("claude-code", &view);
    write(&root, "Plan first.");
    run(
        &root,
        &["memory", "brief", "--provider", "claude-code"],
        &start.unwrap(),
    );
    assert!(
        view.join(".claude/ivar/preferences/agents/s1.json")
            .is_file()
    );
    assert!(!root.join(".ivar/context/preferences").exists());

    write(&root, "Plan in issues.");
    let slice = run(
        &root,
        &["guard", "--provider", "claude-code", "--slice", "1"],
        &call,
    );
    assert!(!slice.contains("Plan in issues."));
    let notice = run(&root, &["guard", "--provider", "claude-code"], &call);
    assert!(
        notice.contains("changed: Plan (shared): Plan in issues."),
        "{notice}"
    );
}

#[test]
fn omp_conversations_have_independent_baselines() {
    let (_guard, root) = hall_root();
    run_ok(&root, &["init"]);
    write(&root, "Plan first.");
    let (start, call) = payloads("omp", &root);
    run(
        &root,
        &["memory", "brief", "--provider", "omp"],
        &start.unwrap(),
    );

    write(&root, "Plan in issues.");
    let mut other = call.clone();
    other["session"] = json!("s2");
    assert!(!run(&root, &["guard", "--provider", "omp"], &other).contains("Plan"));
    assert!(run(&root, &["guard", "--provider", "omp"], &call).contains("changed: Plan"));
}

#[test]
#[ignore = "run with --ignored --profile e2e on a quiet machine"]
#[allow(
    clippy::print_stdout,
    reason = "report the measured p95 with --nocapture"
)]
fn fifty_pages_keep_the_guard_p95_under_one_hundred_milliseconds() {
    let (_guard, root) = hall_root();
    run_ok(&root, &["init"]);
    for n in 0..50 {
        let path = root.join(format!("docs/memory/preference/p{n}.md"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            format!("---\ntitle: P{n}\n---\n{}\n", "rule ".repeat(200)),
        )
        .unwrap();
    }
    let (_, call) = payloads("claude-code", &root);
    let mut samples: Vec<std::time::Duration> = (0..40)
        .map(|_| {
            let started = std::time::Instant::now();
            run(&root, &["guard", "--provider", "claude-code"], &call);
            started.elapsed()
        })
        .collect();
    samples.sort();
    let p95 = samples[37];
    println!("guard p95 with 50 pages: {p95:?}");
    assert!(p95 < std::time::Duration::from_millis(100), "p95 {p95:?}");
}
