#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[cfg(target_os = "linux")]
use crate::common::{hall_root, ivar, write_executable};

#[cfg(target_os = "linux")]
fn launch_with_fake_claude(
    home: &camino::Utf8Path,
    hall: &camino::Utf8Path,
) -> (std::process::Output, String) {
    let bin = home.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    write_executable(
        &bin.join("claude"),
        "#!/bin/sh\n[ \"$1\" = --version ] && { echo 2.0.0; exit 0; }\n\
         [ -d \"$HOME/.ivar/global\" ] && echo global-ready || echo global-missing\n\
         if [ -d \"$HOME/.ivar/global\" ]; then \"$IVAR_BIN\" skill create -g notes --description 'Take notes' >/dev/null && echo create-ok || echo create-failed; fi\n\
         (printf x > \"$HOME/outside.txt\") 2>/dev/null && echo home-write-allowed || echo home-write-denied\n",
    );
    ivar()
        .current_dir(hall)
        .args(["init", "--provider", "claude-code"])
        .env("HOME", home)
        .assert()
        .success();
    ivar()
        .current_dir(hall)
        .arg("sync")
        .env("HOME", home)
        .assert()
        .success();
    let output = ivar()
        .current_dir(hall)
        .args(["session", "start", "--detached", "--json"])
        .env("HOME", home)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let session: serde_json::Value = serde_json::from_slice(&output).unwrap();
    let id = session["session_id"].as_str().unwrap().to_owned();
    let path = format!("{}:{}/", bin, std::env::var("PATH").unwrap_or_default());
    let output = ivar()
        .current_dir(hall)
        .args(["session", "sandbox", "--session", &id, "--", "claude"])
        .env("HOME", home)
        .env("PATH", path)
        .env("IVAR_BIN", std::env::var("CARGO_BIN_EXE_ivar").unwrap())
        .output()
        .unwrap();
    (output, id)
}

#[test]
#[cfg(target_os = "linux")]
fn the_agent_of_a_session_creates_a_global_skill() {
    let (_guard, hall) = hall_root();
    let home = hall.parent().unwrap().join("isolated-home");
    std::fs::create_dir_all(&home).unwrap();
    let (output, _) = launch_with_fake_claude(&home, &hall);
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    if stderr.contains("write guard: unavailable") {
        assert!(stdout.contains("global-missing"));
        assert!(stdout.contains("home-write-allowed"));
        assert!(!home.join(".ivar/global").exists());
    } else {
        assert!(stdout.contains("global-ready"));
        assert!(stdout.contains("create-ok"), "{stdout}");
        assert!(stdout.contains("home-write-denied"));
        assert!(home.join(".ivar/global").is_dir());
        assert!(home.join(".claude/skills/notes/SKILL.md").is_file());
    }
}

#[test]
#[cfg(target_os = "linux")]
fn a_session_opens_without_the_global_skills() {
    let (_guard, hall) = hall_root();
    let home = hall.parent().unwrap().join("isolated-home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(home.join(".ivar"), "file").unwrap();
    let (output, _) = launch_with_fake_claude(&home, &hall);
    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !stderr.contains("write guard: unavailable") {
        assert!(
            stderr.contains("[ivar] warning: global skills:"),
            "{stderr}"
        );
    }
}
