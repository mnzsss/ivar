//! A Codex session end to end: `provider add codex`, `ivar sync`, a session
//! opened and resumed, the guard run as Codex's `PreToolUse` hook, and
//! `provider remove codex`. Payload and config shapes are the ones measured
//! against codex-cli 0.172.0 (see `providers::codex`).

use camino::{Utf8Path, Utf8PathBuf};

use super::support::{home, isolated_ivar, one_repo_hall, run_ok};
use crate::common::hall_root;

fn read(path: &Utf8Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

/// `ivar guard --provider codex` as Codex's hook runs it: payload on stdin,
/// JSON on stdout.
fn guard(root: &Utf8Path, session: &str, payload: &serde_json::Value) -> serde_json::Value {
    let output = isolated_ivar(&home(root))
        .current_dir(root)
        // The sandbox exports the session id to the agent, hooks included.
        .env("IVAR_SESSION_ID", session)
        .args(["guard", "--provider", "codex"])
        .write_stdin(payload.to_string())
        .output()
        .unwrap();
    assert!(output.status.success(), "the guard exits 0 and speaks JSON");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
#[allow(clippy::too_many_lines)]
fn a_codex_session_has_its_config_its_guard_and_its_launch() {
    let (_guard, root) = hall_root();
    one_repo_hall(&root);
    // The user's own config, which `ivar sync` must leave alone.
    std::fs::create_dir_all(root.join(".codex")).unwrap();
    std::fs::write(
        root.join(".codex/config.toml"),
        "# mine\nmodel = \"gpt-5\"\n",
    )
    .unwrap();
    // The fixture manifest predates the current schema, which `provider
    // remove` refuses to write over, so declare Codex at the current one.
    let manifest = read(&root.join("ivar.json"))
        .replace(
            r#""available":["claude-code"]"#,
            r#""available":["claude-code","codex"]"#,
        )
        .replace(
            r#""version":1"#,
            r#""integration":{"strategy":"squash","via":"local"},"version":5"#,
        );
    std::fs::write(root.join("ivar.json"), manifest).unwrap();
    run_ok(&root, &["sync"]);

    // Everything Codex needs, at the hall root.
    let config = read(&root.join(".codex/config.toml"));
    assert!(
        config.starts_with("# mine\nmodel = \"gpt-5\"\n"),
        "{config}"
    );
    let hooks: serde_json::Value =
        serde_json::from_str(&read(&root.join(".codex/hooks.json"))).unwrap();
    assert_eq!(
        hooks["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
        "ivar guard --provider codex"
    );
    assert!(root.join(".agents/skills").is_dir());
    let prompts: Vec<_> = std::fs::read_dir(root.join(".codex/prompts"))
        .unwrap()
        .flatten()
        .collect();
    assert!(
        prompts
            .iter()
            .all(|entry| entry.file_name().to_string_lossy().starts_with("ivar-")),
        "{prompts:?}"
    );
    assert!(!prompts.is_empty());
    assert!(read(&root.join("AGENTS.md")).contains("ivar:managed"));

    // A second run changes nothing.
    let before = (
        read(&root.join(".codex/config.toml")),
        read(&root.join(".codex/hooks.json")),
        read(&root.join("AGENTS.md")),
    );
    let again = run_ok(&root, &["sync"]);
    assert_eq!(
        before,
        (
            read(&root.join(".codex/config.toml")),
            read(&root.join(".codex/hooks.json")),
            read(&root.join("AGENTS.md")),
        )
    );
    let entries = again["data"]["entries"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        entries
            .iter()
            .filter(|entry| entry["surface"] == "codex")
            .all(|entry| entry["change"] == "unchanged"),
        "{again}"
    );

    // A session opens in the view dir with `codex` as its launch.
    run_ok(&root, &["feature", "create", "codex-feat"]);
    let started = run_ok(
        &root,
        &[
            "session",
            "start",
            "codex-feat",
            "--detached",
            "--provider",
            "codex",
            "--resume",
            "--prompt",
            "-keep going",
        ],
    );
    let launch = started["data"]["launch_command"]
        .as_str()
        .or_else(|| started["launch_command"].as_str())
        .unwrap_or_default()
        .to_owned();
    assert!(launch.contains("--resume"), "{started}");
    assert!(launch.contains("--prompt='-keep going'"), "{started}");
    assert!(launch.ends_with("-- codex"), "{launch}");
    let view = Utf8PathBuf::from(
        started["data"]["view_dir"]
            .as_str()
            .or_else(|| started["view_dir"].as_str())
            .unwrap(),
    );
    assert!(view.join("AGENTS.md").is_file(), "{started}");
    let session = started["session_id"].as_str().unwrap().to_owned();

    // The guard blocks a patch outside the writable set, and passes one inside.
    let patch = |file: &Utf8Path| {
        serde_json::json!({
            "session_id": "s-1",
            "cwd": view,
            "hook_event_name": "PreToolUse",
            "tool_name": "apply_patch",
            "tool_input": { "command": format!("*** Begin Patch\n*** Add File: {file}\n+x\n*** End Patch\n") },
            "tool_use_id": "call_1",
        })
    };
    let denied = guard(&root, &session, &patch(Utf8Path::new("/etc/outside.txt")));
    assert_eq!(
        denied["hookSpecificOutput"]["permissionDecision"], "deny",
        "{denied}"
    );
    let allowed = guard(&root, &session, &patch(&view.join("notes.md")));
    assert!(
        allowed["hookSpecificOutput"]["permissionDecision"].is_null(),
        "Codex rejects an explicit allow: {allowed}"
    );
    let hook_file = guard(&root, &session, &patch(&root.join(".codex/hooks.json")));
    assert_eq!(
        hook_file["hookSpecificOutput"]["permissionDecision"], "deny",
        "the hooks file is guard-protected: {hook_file}"
    );
    let config_file = guard(&root, &session, &patch(&root.join(".codex/config.toml")));
    assert_eq!(
        config_file["hookSpecificOutput"]["permissionDecision"], "deny",
        "config.toml carries hooks too: {config_file}"
    );

    // Removing the provider takes only what ivar owns.
    run_ok(&root, &["provider", "remove", "codex"]);
    assert_eq!(
        read(&root.join(".codex/config.toml")),
        "# mine\nmodel = \"gpt-5\"\n"
    );
    assert!(!root.join(".codex/hooks.json").exists());
    assert!(!root.join(".codex/prompts").exists());
}
