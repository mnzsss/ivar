#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::common::{hall_root, ivar};

#[test]
fn status_lists_agents_as_json() {
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    std::fs::create_dir_all(root.join("agents")).unwrap();
    std::fs::write(
        root.join("agents/nightly.md"),
        "---\nschedule: \"@daily\"\ntool: claude\n---\nGo.\n",
    )
    .unwrap();

    let output = ivar()
        .current_dir(&root)
        .args(["--json", "agent", "status"])
        .env("XDG_CONFIG_HOME", root.join("xdg").as_str())
        .assert()
        .code(0)
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).expect("valid json");
    assert_eq!(value["agents"][0]["name"], "nightly");
    assert_eq!(value["agents"][0]["on_calendar"], "*-*-* 00:00:00");
    assert_eq!(value["agents"][0]["sync"]["state"], "not_installed");
}

#[test]
fn an_invalid_agent_fails_run_with_exit_code_and_field() {
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    std::fs::create_dir_all(root.join("agents")).unwrap();
    std::fs::write(
        root.join("agents/bad.md"),
        "---\nschedule: \"@reboot\"\ntool: claude\n---\n",
    )
    .unwrap();
    let output = ivar()
        .current_dir(&root)
        .args(["--json", "agent", "run", "bad"])
        .assert()
        .failure()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).expect("valid json");
    assert_eq!(value["code"], "agent.invalid");
    assert!(value["what"].as_str().unwrap().contains("`schedule`"));
}

#[test]
#[cfg(target_os = "linux")]
#[expect(clippy::print_stderr, reason = "a Landlock-less kernel skips visibly")]
fn the_host_sandbox_lets_a_command_write_only_inside_its_roots() {
    let (_guard, root) = hall_root();
    let inside = root.join("inside");
    let outside = root.join("outside");
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let output = ivar()
        .current_dir(&root)
        .args([
            "--json",
            "agent",
            "sandbox",
            "--write",
            inside.as_str(),
            "--",
            "sh",
            "-c",
        ])
        .arg(format!(
            "echo ok > {inside}/kept; echo no > {outside}/leaked; true"
        ))
        .output()
        .unwrap();
    if String::from_utf8_lossy(&output.stdout).contains("agent.landlock_unavailable") {
        eprintln!("skipped: this kernel has no Landlock");
        return;
    }
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        std::fs::read_to_string(inside.join("kept")).unwrap(),
        "ok\n"
    );
    assert!(!outside.join("leaked").exists());
}

#[test]
#[cfg(target_os = "linux")]
#[expect(clippy::print_stderr, reason = "a Landlock-less kernel skips visibly")]
fn a_host_run_writes_its_private_state_dir_and_scratch_but_not_home() {
    use std::os::unix::fs::PermissionsExt;
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    let home = root.parent().unwrap().join("home");
    let bin = root.parent().unwrap().join("bin");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::write(home.join(".claude/.credentials.json"), "{\"token\":\"x\"}").unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(
        bin.join("claude"),
        "#!/bin/sh\n\
         [ \"$1\" = --version ] && { echo 2.0.0; exit 0; }\n\
         printf x > \"$CLAUDE_CONFIG_DIR/.tmp\" && mv \"$CLAUDE_CONFIG_DIR/.tmp\" \"$CLAUDE_CONFIG_DIR/state\" && echo state-ok\n\
         printf x > \"$TMPDIR/t\" && echo tmp-ok\n\
         [ \"$TMP\" = \"$TMPDIR\" ] && [ \"$TEMP\" = \"$TMPDIR\" ] && echo tmp-vars-ok\n\
         printf x > \"$(mktemp)\" && echo mktemp-ok\n\
         (printf x > \"$HOME/x\") 2>/dev/null && echo home-WRITTEN || echo home-denied\n\
         (printf x > \"$HOME/.claude/settings.json\") 2>/dev/null && echo config-WRITTEN || echo config-denied\n",
    )
    .unwrap();
    std::fs::set_permissions(bin.join("claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(root.join("agents")).unwrap();
    std::fs::write(
        root.join("agents/nightly.md"),
        "---\nschedule: \"@daily\"\nruntime: host\ntool: claude\n---\nGo.\n",
    )
    .unwrap();
    let output = ivar()
        .current_dir(&root)
        .env("HOME", home.as_str())
        .env("PATH", format!("{bin}:{}", std::env::var("PATH").unwrap()))
        .args(["--json", "agent", "run", "nightly", "--wait"])
        .output()
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).expect("valid json");
    let text = value["output"].as_str().unwrap_or_default().to_owned();
    if text.contains("Landlock") {
        assert_eq!(value["outcome"], "blocked");
        eprintln!("skipped: this kernel has no Landlock");
        return;
    }
    assert_eq!(value["outcome"], "succeeded", "{value}");
    for line in [
        "state-ok",
        "tmp-ok",
        "tmp-vars-ok",
        "mktemp-ok",
        "home-denied",
        "config-denied",
    ] {
        assert!(text.contains(line), "{line} missing from {text}");
    }
    assert!(
        root.join(".ivar/agents/state/nightly/claude/state")
            .exists()
    );
    assert!(!home.join(".claude/state").exists());
    assert!(!home.join("x").exists());
}

#[test]
#[cfg(target_os = "linux")]
fn a_manual_run_returns_before_the_agent_ends_and_still_writes_its_receipt() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    let home = root.parent().unwrap().join("home");
    let bin = root.parent().unwrap().join("bin");
    let go = root.parent().unwrap().join("go");
    std::fs::create_dir_all(home.join(".claude")).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(
        bin.join("claude"),
        format!("#!/bin/sh\nwhile [ ! -e {go} ]; do sleep 0.1; done\necho done\n"),
    )
    .unwrap();
    std::fs::set_permissions(bin.join("claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::create_dir_all(root.join("agents")).unwrap();
    std::fs::write(
        root.join("agents/nightly.md"),
        "---\nschedule: \"@daily\"\nruntime: host\ntool: claude\n---\nGo.\n",
    )
    .unwrap();

    let output = ivar()
        .current_dir(&root)
        .env("HOME", home.as_str())
        .env("PATH", format!("{bin}:{}", std::env::var("PATH").unwrap()))
        .args(["--json", "agent", "run", "nightly"])
        .timeout(Duration::from_secs(20))
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).expect("valid json");
    assert_eq!(value["agent"], "nightly");

    std::fs::write(&go, "").unwrap();
    let runs = root.join(".ivar/agents/runs/nightly");
    let deadline = Instant::now() + Duration::from_secs(60);
    let has_receipt = || {
        std::fs::read_dir(&runs).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|e| e.path().extension().is_some_and(|x| x == "json"))
        })
    };
    while !has_receipt() {
        assert!(Instant::now() < deadline, "no receipt under {runs}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
#[cfg(target_os = "linux")]
fn doctor_reports_a_missing_host_tool_as_json() {
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    std::fs::create_dir_all(root.join("agents")).unwrap();
    std::fs::write(
        root.join("agents/local.md"),
        "---\nschedule: \"@daily\"\nruntime: host\ntool: codex\n---\nGo.\n",
    )
    .unwrap();
    let empty_path = root.parent().unwrap().join("empty-bin");
    std::fs::create_dir_all(&empty_path).unwrap();
    let output = ivar()
        .current_dir(&root)
        .env("PATH", empty_path.as_str())
        .args(["--json", "doctor"])
        .output()
        .unwrap();
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).expect("valid json");
    let finding = value["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "agent.tool_missing")
        .expect("agent.tool_missing finding");
    assert!(finding["message"].as_str().unwrap().contains("`codex`"));
    assert!(
        finding["fix"]["action"]
            .as_str()
            .unwrap()
            .contains("Install `codex`")
    );
}

#[test]
#[cfg(not(target_os = "linux"))]
fn doctor_reports_unsupported_agents_without_linux_fixes() {
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    // Without sync the capture hook is missing, an error of its own.
    ivar().current_dir(&root).arg("sync").assert().success();
    std::fs::create_dir_all(root.join("agents")).unwrap();
    for definition in [
        "---\nschedule: \"@daily\"\nruntime: host\ntool: codex\n---\nGo.\n",
        "---\nschedule: \"@daily\"\nruntime: docker\ntool: claude\n---\nGo.\n",
        "---\nschedule: \"@reboot\"\ntool: claude\n---\n",
    ] {
        std::fs::write(root.join("agents/local.md"), definition).unwrap();
        let output = ivar()
            .current_dir(&root)
            .args(["--json", "doctor"])
            .output()
            .unwrap();
        assert!(output.status.success());
        let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let findings: Vec<_> = value["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["code"].as_str().unwrap().starts_with("agent."))
            .collect();
        assert_eq!(findings.len(), 1, "{value}");
        assert_eq!(findings[0]["code"], "agent.unsupported_platform");
        let output = ivar().current_dir(&root).arg("doctor").output().unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains("agent.unsupported_platform"), "{text}");
        for misleading in ["systemctl", "loginctl", "lsm=landlock", "runtime: docker"] {
            assert!(!text.contains(misleading), "{text}");
        }
    }
}

#[test]
fn logs_read_a_task_after_its_file_moved_to_done() {
    let (_guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    let runs = root.join(".ivar/agents/runs/once");
    std::fs::create_dir_all(&runs).unwrap();
    std::fs::write(
        runs.join("20261108T090000Z-aaaaaaaa.json"),
        serde_json::json!({
            "version": 1,
            "run_id": "20261108T090000Z-aaaaaaaa",
            "agent": "once",
            "trigger": "schedule",
            "started_at": "2026-11-08T09:00:00Z",
            "ended_at": "2026-11-08T09:00:05Z",
            "outcome": "succeeded",
            "output": "all done\n",
        })
        .to_string(),
    )
    .unwrap();
    std::fs::create_dir_all(root.join("agents/done")).unwrap();
    std::fs::write(
        root.join("agents/done/once.2026-11-08T0900.md"),
        "---\nat: 2026-11-08T09:00\ntool: claude\n---\nLook.\n",
    )
    .unwrap();

    let output = ivar()
        .current_dir(&root)
        .args(["--json", "agent", "logs", "once"])
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).expect("valid json");
    assert_eq!(value["agent"], "once");
    assert_eq!(value["run_id"], "20261108T090000Z-aaaaaaaa");
    assert_eq!(value["output"], "all done\n");

    let output = ivar()
        .current_dir(&root)
        .args(["--json", "agent", "logs", "ghost"])
        .assert()
        .failure()
        .get_output()
        .stdout
        .clone();
    let value: serde_json::Value = serde_json::from_slice(&output).expect("valid json");
    assert_eq!(value["code"], "agent.not_found");
}
