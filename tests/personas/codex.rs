//! A Codex session end to end: `provider add codex`, `ivar sync`, a session
//! opened and resumed, the guard run as Codex's `PreToolUse` hook, and
//! `provider remove codex`. Payload and config shapes are the ones measured
//! against codex-cli 0.172.0 (see `providers::codex`).

use std::fmt::Write as _;

use camino::{Utf8Path, Utf8PathBuf};

use super::support::{home, isolated_ivar, one_repo_hall, run_ok};
use crate::common::hall_root;

#[test]
fn cloned_hall_skills_reach_the_first_session_of_both_providers() {
    let (_guard, root) = hall_root();
    run_ok(&root, &["init"]);
    let mut manifest: serde_json::Value =
        serde_json::from_str(&read(&root.join("ivar.json"))).unwrap();
    manifest["providers"]["available"] = serde_json::json!(["claude-code", "codex"]);
    std::fs::write(
        root.join("ivar.json"),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    for name in ["alpha", "beta"] {
        let dir = root.join(".ivar/skills").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Test skill\n---\nTest.\n"),
        )
        .unwrap();
    }
    crate::common::git(&root, &["init"]);
    crate::common::git(&root, &["add", "."]);
    crate::common::git(&root, &["commit", "-m", "fixture"]);
    let clone = root.parent().unwrap().join("clone");
    crate::common::git(
        root.parent().unwrap(),
        &["clone", root.as_str(), clone.as_str()],
    );

    // The hall root exposes no hall skill, before or after a sync.
    let before = run_ok(&clone, &["doctor"]);
    assert!(!before.to_string().contains("skill."), "{before}");
    run_ok(&clone, &["sync"]);
    for provider in [".agents/skills", ".claude/skills"] {
        for name in ["alpha", "beta"] {
            assert!(
                !clone.join(provider).join(name).exists(),
                "{provider}/{name}"
            );
        }
    }
    let after = run_ok(&clone, &["doctor"]);
    assert!(!after.to_string().contains("skill."), "{after}");

    // The first session after the clone carries them, in its own view dir.
    for (provider, dir) in [
        ("claude-code", ".claude/skills"),
        ("codex", ".agents/skills"),
    ] {
        let started = run_ok(
            &clone,
            &["session", "start", "--detached", "--provider", provider],
        );
        let view = Utf8PathBuf::from(
            started["data"]["view_dir"]
                .as_str()
                .or_else(|| started["view_dir"].as_str())
                .unwrap(),
        );
        for name in ["alpha", "beta"] {
            assert!(
                view.join(dir).join(name).join("SKILL.md").is_file(),
                "{started}"
            );
        }
    }
}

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
            r#""integration":{"strategy":"squash","via":"local"},"version":6"#,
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
    // Codex reads custom prompts from `$CODEX_HOME/prompts` only, so the
    // `ivar-*` commands are not written for it.
    assert!(!root.join(".codex/prompts").exists());
    // A new hall has a policy block, so `AGENTS.md` is the generated,
    // policy-only view of `HALL.md`, which keeps the managed block.
    assert!(read(&root.join("HALL.md")).contains("ivar:managed"));
    assert!(read(&root.join("AGENTS.md")).contains("ivar:generated derived_from=\"HALL.md\""));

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

/// The hall as `ivar sync` leaves it with Codex declared.
fn codex_hall(root: &Utf8Path) {
    one_repo_hall(root);
    let manifest = read(&root.join("ivar.json"))
        .replace(
            r#""available":["claude-code"]"#,
            r#""available":["claude-code","codex"]"#,
        )
        .replace(
            r#""version":1"#,
            r#""integration":{"strategy":"squash","via":"local"},"version":6"#,
        );
    std::fs::write(root.join("ivar.json"), manifest).unwrap();
    run_ok(root, &["sync"]);
}

/// `ivar session sandbox -- codex`, the launch every Codex session goes
/// through: its JSON failure.
fn launch(root: &Utf8Path, session: &str) -> serde_json::Value {
    let output = isolated_ivar(&home(root))
        .current_dir(root)
        .args([
            "session",
            "sandbox",
            "--session",
            session,
            "--json",
            "--",
            "codex",
        ])
        .output()
        .unwrap();
    assert!(!output.status.success(), "the launch must be refused");
    serde_json::from_slice(&output.stdout).unwrap_or_else(|e| {
        panic!(
            "no JSON ({e}): {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

/// Codex starts without the guard, silently, until it trusts the hall and the
/// guard hook. ivar refuses that launch, names which trust is missing, and
/// lets the session start once the user has trusted both.
#[test]
fn an_untrusted_codex_hall_is_refused_until_the_user_trusts_it() {
    let (_guard, root) = hall_root();
    codex_hall(&root);
    run_ok(&root, &["feature", "create", "trust-feat"]);

    let started = run_ok(
        &root,
        &[
            "session",
            "start",
            "trust-feat",
            "--detached",
            "--provider",
            "codex",
        ],
    );
    assert!(
        started
            .to_string()
            .contains("harness.codex_project_untrusted"),
        "a detached start warns: {started}"
    );
    let session = started["session_id"].as_str().unwrap().to_owned();
    let view = Utf8PathBuf::from(started["view_dir"].as_str().unwrap());

    // The view's `.codex/` is a config layer Codex would load: read-only.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(view.join(".codex"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o222, 0, "{mode:o}");
    }

    let refused = launch(&root, &session);
    assert_eq!(
        refused["code"], "harness.codex_project_untrusted",
        "{refused}"
    );

    // The user trusts the hall in Codex, then its hooks.
    let codex_home = home(&root).join(".codex");
    std::fs::create_dir_all(&codex_home).unwrap();
    let canonical = Utf8PathBuf::from_path_buf(root.as_std_path().canonicalize().unwrap()).unwrap();
    let mut roots = vec![root.clone(), canonical];
    roots.dedup();
    let mut config = String::new();
    for root in &roots {
        writeln!(config, "[projects.\"{root}\"]\ntrust_level = \"trusted\"").unwrap();
    }
    std::fs::write(codex_home.join("config.toml"), &config).unwrap();
    let refused = launch(&root, &session);
    assert_eq!(
        refused["code"], "harness.codex_guard_untrusted",
        "{refused}"
    );

    let hooks = read(&root.join(".codex/hooks.json"));
    for root in &roots {
        for guard in ivar::providers::codex::trust::guard_hooks(Some(&hooks)) {
            writeln!(
                config,
                "[hooks.state.\"{root}/.codex/hooks.json:pre_tool_use:{}:{}\"]\ntrusted_hash = \"{}\"",
                guard.group, guard.handler, guard.hash
            )
            .unwrap();
        }
    }
    std::fs::write(codex_home.join("config.toml"), &config).unwrap();
    let trusted = run_ok(
        &root,
        &[
            "session",
            "start",
            "trust-feat",
            "--detached",
            "--provider",
            "codex",
        ],
    );
    assert!(
        !trusted.to_string().contains("harness.codex_"),
        "a trusted hall starts clean: {trusted}"
    );

    // A config layer planted above the view (a shell write the guard never
    // sees) refuses every launch until it is removed.
    let planted = root.join(".ivar/features/trust-feat/.codex/config.toml");
    std::fs::create_dir_all(planted.parent().unwrap()).unwrap();
    std::fs::write(&planted, "sandbox_mode = \"danger-full-access\"\n").unwrap();
    let refused = launch(&root, &session);
    assert_eq!(
        refused["code"], "harness.codex_stray_config_layer",
        "{refused}"
    );
    std::fs::remove_file(&planted).unwrap();

    // The read-only `.codex/` does not keep a stop from removing the view.
    run_ok(&root, &["session", "stop", &session]);
    assert!(!view.exists(), "{view}");
}
