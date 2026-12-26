//! A repo instruction file is loaded on use, and `context.size` still checks
//! it against the limit its provider declares.

#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use camino::Utf8Path;
use serde_json::{Value, json};

use crate::common::{hall_root, ivar};

/// The `context.size` subjects of a Codex hall whose repo `repo-a` has an
/// oversized `AGENTS.md`, after `share` has added to it.
fn oversized(share: impl FnOnce(&Utf8Path, &Utf8Path)) -> Vec<String> {
    let (_guard, root) = hall_root();
    let home = root.parent().unwrap().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let run = |args: &[&str]| {
        ivar()
            .current_dir(&root)
            .env("HOME", &home)
            .args(args)
            .output()
            .unwrap()
    };
    run(&["init", "--provider", "codex"]);
    run(&["sync"]);
    let path = root.join("ivar.json");
    let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    manifest["repos"] = json!([
        {"name": "repo-a", "url": "https://example.invalid/a.git", "default_branch": "main"}
    ]);
    std::fs::write(&path, manifest.to_string()).unwrap();
    let worktree = root.join(".ivar/repos/repo-a/main");
    std::fs::create_dir_all(&worktree).unwrap();
    std::fs::write(worktree.join("AGENTS.md"), "rule\n".repeat(8_200)).unwrap();
    share(&root, &worktree.join("AGENTS.md"));

    let output = run(&["--json", "doctor"]);

    let doctor: Value = serde_json::from_slice(&output.stdout).unwrap();
    let size: Vec<&Value> = doctor["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "context.size")
        .collect();
    assert_eq!(output.status.code(), Some(1));
    size.iter()
        .map(|f| f["subject"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn an_oversized_repo_agents_md_still_exceeds_the_codex_limit() {
    assert_eq!(oversized(|_, _| {}), ["repo-a/AGENTS.md"]);
}

#[cfg(unix)]
#[test]
fn a_link_from_above_the_hall_does_not_hide_the_repo_file_size() {
    let subjects = oversized(|root, agents| {
        std::os::unix::fs::symlink(agents, root.parent().unwrap().join("AGENTS.md")).unwrap();
    });

    assert_eq!(subjects, ["repo-a/AGENTS.md"]);
}
