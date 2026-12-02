#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

/// The `hooks.json` ivar writes, as `ivar sync` renders its `PreToolUse`.
const HOOKS: &str = r#"{"hooks":{"PreToolUse":[{"matcher":"","hooks":[{"type":"command","command":"ivar guard --provider codex"}]}]}}"#;

/// The `currentHash` codex-cli 0.173.0 reported through `hooks/list` for the
/// guard hook in [`HOOKS`].
const GUARD_HASH: &str = "sha256:277c11d493f34fa8c9e39a6ff4194686ea1e50d699386e51bf71dd183f5ca62c";

fn roots() -> Vec<Utf8PathBuf> {
    vec![Utf8PathBuf::from("/h/hall")]
}

fn trusted_project() -> String {
    "[projects.\"/h/hall\"]\ntrust_level = \"trusted\"\n".to_owned()
}

fn trusted_guard(hash: &str) -> String {
    format!(
        "{}\n[hooks.state.\"/h/hall/.codex/hooks.json:pre_tool_use:0:0\"]\ntrusted_hash = \"{hash}\"\n",
        trusted_project()
    )
}

fn run(config: Option<&str>, hooks: Option<&str>, bypass: bool) -> Result<(), Failure> {
    let roots = roots();
    check(&Inputs {
        roots: &roots,
        config_path: Utf8Path::new("/h/.codex/config.toml"),
        config,
        hooks,
        bypass,
    })
}

#[test]
fn the_guard_hash_matches_what_codex_reports() {
    let guards = guard_hooks(Some(HOOKS));
    assert_eq!(
        guards,
        [GuardHook {
            group: 0,
            handler: 0,
            hash: GUARD_HASH.to_owned(),
        }]
    );
}

/// A hook from a user's `~/.codex/hooks.json`, with an explicit timeout and no
/// matcher, against the `trusted_hash` codex-cli 0.173.0 wrote for it.
#[test]
fn the_hash_drops_an_absent_matcher_and_keeps_an_explicit_timeout() {
    let handler = serde_json::json!({"type": "command", "command": "/bin/true", "timeout": 10});
    let without = hook_hash("pre_tool_use", None, &handler);
    let with = hook_hash("pre_tool_use", Some(""), &handler);
    assert_ne!(without, with);
    let defaulted = hook_hash(
        "pre_tool_use",
        None,
        &serde_json::json!({"type": "command", "command": "/bin/true", "timeout": 600}),
    );
    assert_eq!(
        defaulted,
        hook_hash(
            "pre_tool_use",
            None,
            &serde_json::json!({"type": "command", "command": "/bin/true"}),
        )
    );
}

#[test]
fn a_trusted_project_and_guard_pass() {
    run(Some(&trusted_guard(GUARD_HASH)), Some(HOOKS), false).unwrap();
}

#[test]
fn an_untrusted_project_is_refused_even_with_the_bypass() {
    for config in [None, Some("[projects.\"/h\"]\ntrust_level = \"trusted\"\n")] {
        let failure = run(config, Some(HOOKS), true).unwrap_err();
        assert_eq!(failure.code, "harness.codex_project_untrusted");
        assert!(!failure.fix_actions.is_empty());
    }
}

#[test]
fn an_untrusted_guard_is_refused() {
    let failure = run(Some(&trusted_project()), Some(HOOKS), false).unwrap_err();
    assert_eq!(failure.code, "harness.codex_guard_untrusted");
    assert_eq!(
        failure.actual.as_deref(),
        Some("the guard hook has never been trusted")
    );
}

#[test]
fn a_guard_trusted_under_an_older_hash_is_refused() {
    let failure = run(Some(&trusted_guard("sha256:old")), Some(HOOKS), false).unwrap_err();
    assert_eq!(failure.code, "harness.codex_guard_untrusted");
    assert_eq!(
        failure.actual.as_deref(),
        Some("the guard hook changed since it was trusted")
    );
}

#[test]
fn a_disabled_guard_is_refused() {
    let config = format!("{}enabled = false\n", trusted_guard(GUARD_HASH));
    let failure = run(Some(&config), Some(HOOKS), false).unwrap_err();
    assert_eq!(
        failure.actual.as_deref(),
        Some("the guard hook is disabled in Codex")
    );
}

#[test]
fn the_bypass_skips_the_hook_trust_only() {
    run(Some(&trusted_project()), Some(HOOKS), true).unwrap();
}

#[test]
fn a_missing_guard_asks_for_a_sync() {
    let failure = run(Some(&trusted_project()), None, false).unwrap_err();
    assert_eq!(failure.code, "harness.codex_guard_missing");
}

/// Codex keys trust by the path it was given; either spelling of the root
/// counts.
#[test]
fn the_canonical_root_is_looked_up_too() {
    let roots = vec![
        Utf8PathBuf::from("/link/hall"),
        Utf8PathBuf::from("/h/hall"),
    ];
    check(&Inputs {
        roots: &roots,
        config_path: Utf8Path::new("/h/.codex/config.toml"),
        config: Some(&trusted_guard(GUARD_HASH)),
        hooks: Some(HOOKS),
        bypass: false,
    })
    .unwrap();
}

#[test]
fn invalid_codex_home_config_is_refused() {
    let failure = run(Some("[[nope"), Some(HOOKS), false).unwrap_err();
    assert_eq!(failure.code, "harness.codex_home_config_invalid");
}

#[test]
fn a_config_layer_between_the_session_and_the_hall_root_is_found() {
    let (_guard, dir) = crate::test_support::utf8_temp_dir();
    let hall = dir.join("hall");
    let view = hall.join(".ivar/features/f/sessions/s");
    std::fs::create_dir_all(&view).unwrap();
    // The hall root's own config is the user's and ivar's: never stray.
    std::fs::create_dir_all(hall.join(".codex")).unwrap();
    std::fs::write(hall.join(".codex/config.toml"), "").unwrap();
    assert!(stray_layers(&hall, &view).is_empty());

    let planted = hall.join(".ivar/features/f/.codex/hooks.json");
    std::fs::create_dir_all(planted.parent().unwrap()).unwrap();
    std::fs::write(&planted, "{}").unwrap();
    assert_eq!(stray_layers(&hall, &view), std::slice::from_ref(&planted));

    let failure = preflight(&hall, &view).unwrap_err();
    assert_eq!(failure.code, "harness.codex_stray_config_layer");
    assert!(failure.what.contains(planted.as_str()), "{}", failure.what);
}

#[test]
fn an_opencode_layer_between_the_session_and_the_hall_root_is_refused() {
    use crate::providers::opencode::layers::preflight;
    let (_guard, dir) = crate::test_support::utf8_temp_dir();
    let hall = dir.join("hall");
    let view = hall.join(".ivar/features/f/sessions/s");
    std::fs::create_dir_all(&view).unwrap();
    // The hall root's own config and the view's commands are never stray.
    std::fs::create_dir_all(hall.join(".opencode/plugins")).unwrap();
    std::fs::write(hall.join(".opencode/plugins/ivar.js"), "").unwrap();
    std::fs::write(hall.join("opencode.json"), "{}").unwrap();
    std::fs::create_dir_all(view.join(".opencode/commands")).unwrap();
    std::fs::create_dir_all(hall.join(".ivar/features/f/.opencode/plugins")).unwrap();
    preflight(&hall, &view).unwrap();

    for planted in [
        hall.join(".ivar/features/f/.opencode/plugin/x.ts"),
        hall.join(".ivar/features/f/.opencode/plugins/x.ts"),
        hall.join(".ivar/features/f/opencode.jsonc"),
        view.join(".opencode/package.json"),
        hall.join(".ivar/.opencode/opencode.json"),
    ] {
        std::fs::create_dir_all(planted.parent().unwrap()).unwrap();
        std::fs::write(&planted, "").unwrap();
        let failure = preflight(&hall, &view).unwrap_err();
        assert_eq!(failure.code, "harness.opencode_stray_config_layer");
        assert!(failure.what.contains(".opencode") || failure.what.contains("opencode.json"));
        std::fs::remove_file(&planted).unwrap();
        preflight(&hall, &view).unwrap();
    }
}
