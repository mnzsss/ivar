#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::domain::mcp::McpServerDef;
use crate::infra::fs;
use crate::test_support::utf8_temp_dir;

fn hall() -> HallName {
    HallName::new("acme").unwrap()
}

fn local(name: &str) -> McpServerDef {
    McpServerDef {
        name: name.to_owned(),
        type_: "local".to_owned(),
        command: Some("ivar".to_owned()),
        args: Some(vec!["graph".to_owned(), "mcp".to_owned()]),
        url: None,
        env: Some([("TOKEN".to_owned(), "$TOKEN".to_owned())].into()),
        oauth: None,
        auth: None,
        tools: None,
    }
}

fn remote(name: &str, url: &str) -> McpServerDef {
    McpServerDef {
        name: name.to_owned(),
        type_: "http".to_owned(),
        command: None,
        args: None,
        url: Some(url.to_owned()),
        env: None,
        oauth: None,
        auth: None,
        tools: None,
    }
}

const USER_CONFIG: &str = r#"# my codex setup
model = "gpt-5"

[mcp_servers.mine]
command = "my-server" # keep this comment
args = ["--flag"]

[profiles.fast]
model = "gpt-5-mini"
"#;

// -- config.toml: MCP ------------------------------------------------------

#[test]
fn servers_materialise_as_codex_tables() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");

    let servers = [
        local("ivar"),
        remote("figma", "https://mcp.figma.com/mcp?x=1"),
    ];
    assert_eq!(
        materialise_mcp(&path, &servers, &hall()).unwrap(),
        Change::Created
    );

    let parsed: toml_edit::DocumentMut = fs::read_text(&path).unwrap().unwrap().parse().unwrap();
    let table = parsed["mcp_servers"].as_table().unwrap();
    // Every server is a stdio table running `ivar mcp proxy <name>`: the
    // command, env and URL stay in `ivar.json`.
    for name in ["ivar", "figma"] {
        let entry = table[format!("acme-{name}").as_str()].as_table().unwrap();
        assert_eq!(entry["command"].as_str(), Some("ivar"), "{name}");
        let args: Vec<&str> = entry["args"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v.as_str())
            .collect();
        assert_eq!(args, ["mcp", "proxy", name]);
        assert!(
            !entry.contains_key("type") && !entry.contains_key("env") && !entry.contains_key("url")
        );
    }
}

#[test]
fn a_second_run_changes_nothing() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(&path, USER_CONFIG).unwrap();
    let servers = [local("ivar"), remote("figma", "https://f.example/mcp")];

    assert_eq!(
        materialise_mcp(&path, &servers, &hall()).unwrap(),
        Change::Updated
    );
    let first = fs::read_text(&path).unwrap().unwrap();
    assert_eq!(
        materialise_mcp(&path, &servers, &hall()).unwrap(),
        Change::Unchanged
    );
    assert_eq!(fs::read_text(&path).unwrap().unwrap(), first);
}

#[test]
fn user_keys_comments_and_servers_survive() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(&path, USER_CONFIG).unwrap();

    materialise_mcp(&path, &[local("ivar")], &hall()).unwrap();

    let text = fs::read_text(&path).unwrap().unwrap();
    assert!(text.starts_with("# my codex setup\nmodel = \"gpt-5\"\n"));
    assert!(text.contains("command = \"my-server\" # keep this comment"));
    assert!(text.contains("[profiles.fast]"));
    assert!(text.contains("[mcp_servers.acme-ivar]"));
}

#[test]
fn a_dropped_server_leaves_the_table_and_other_halls_stay() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(
        &path,
        "[mcp_servers.other-thing]\ncommand = \"x\"\n\n# managed by ivar (hall: acme)\n[mcp_servers.acme-old]\ncommand = \"old\"\n",
    )
    .unwrap();

    materialise_mcp(&path, &[local("ivar")], &hall()).unwrap();

    let text = fs::read_text(&path).unwrap().unwrap();
    assert!(!text.contains("acme-old"));
    assert!(text.contains("[mcp_servers.other-thing]"));
    assert!(text.contains("[mcp_servers.acme-ivar]"));
}

#[test]
fn unmarked_and_other_hall_servers_with_the_prefix_survive() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(
        &path,
        "[mcp_servers.acme-mine]\ncommand = \"x\"\n\n# managed by ivar (hall: acme-web)\n[mcp_servers.acme-web-api]\ncommand = \"y\"\n",
    )
    .unwrap();

    materialise_mcp(&path, &[], &hall()).unwrap();
    remove_hall_servers(&path, &hall()).unwrap();

    let text = fs::read_text(&path).unwrap().unwrap();
    assert!(text.contains("[mcp_servers.acme-mine]"));
    assert!(text.contains("[mcp_servers.acme-web-api]"));
}

#[test]
fn ivar_commands_match_on_a_word_boundary() {
    assert!(super::is_ivar_command("ivar guard --provider codex"));
    assert!(super::is_ivar_command("ivar guard --provider codex --x"));
    assert!(!super::is_ivar_command("ivar guard --provider codex-extra"));
}

#[test]
fn no_servers_and_no_file_writes_an_empty_config_only_if_needed() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");

    // An empty document renders as empty text: created once, then stable.
    assert_eq!(
        materialise_mcp(&path, &[], &hall()).unwrap(),
        Change::Created
    );
    assert_eq!(fs::read_text(&path).unwrap().unwrap(), "");
    assert_eq!(
        materialise_mcp(&path, &[], &hall()).unwrap(),
        Change::Unchanged
    );
}

#[test]
fn a_config_that_is_not_toml_is_refused_untouched() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(&path, "model = = broken").unwrap();

    let error = materialise_mcp(&path, &[local("ivar")], &hall()).unwrap_err();
    assert!(matches!(error, Error::CodexConfig { .. }), "{error:?}");
    assert_eq!(fs::read_text(&path).unwrap().unwrap(), "model = = broken");
}

#[test]
fn mcp_servers_that_is_not_a_table_is_refused() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(&path, "mcp_servers = 3\n").unwrap();

    assert!(matches!(
        materialise_mcp(&path, &[local("ivar")], &hall()).unwrap_err(),
        Error::CodexConfig { .. }
    ));
}

#[test]
fn an_invalid_transport_is_refused() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    let mut server = local("ivar");
    server.type_ = "carrier-pigeon".to_owned();

    assert!(matches!(
        materialise_mcp(&path, &[server], &hall()).unwrap_err(),
        Error::InvalidMcpTransport { .. }
    ));
    assert!(!path.exists());
}

#[test]
fn removal_takes_only_this_halls_servers() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(&path, USER_CONFIG).unwrap();
    materialise_mcp(&path, &[local("ivar")], &hall()).unwrap();

    assert_eq!(
        remove_hall_servers(&path, &hall()).unwrap(),
        Change::Removed
    );

    assert_eq!(fs::read_text(&path).unwrap().unwrap(), USER_CONFIG);
    assert_eq!(
        remove_hall_servers(&path, &hall()).unwrap(),
        Change::Unchanged
    );
}

#[test]
fn removal_deletes_a_file_that_held_only_ivar_servers() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    materialise_mcp(&path, &[local("ivar")], &hall()).unwrap();

    assert_eq!(
        remove_hall_servers(&path, &hall()).unwrap(),
        Change::Removed
    );
    assert!(!path.exists());
}

#[test]
fn removal_on_an_absent_file_is_unchanged() {
    let (_guard, dir) = utf8_temp_dir();
    assert_eq!(
        remove_hall_servers(&dir.join(".codex/config.toml"), &hall()).unwrap(),
        Change::Unchanged
    );
}

// -- hooks.json ------------------------------------------------------------

fn commands(doc: &serde_json::Value, event: &str) -> Vec<String> {
    doc["hooks"][event]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|group| group["hooks"].as_array().into_iter().flatten())
        .filter_map(|handler| handler["command"].as_str().map(str::to_owned))
        .collect()
}

fn read_json(path: &Utf8Path) -> serde_json::Value {
    serde_json::from_str(&fs::read_text(path).unwrap().unwrap()).unwrap()
}

#[test]
fn hooks_materialise_the_guard_and_are_stable() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/hooks.json");

    assert_eq!(materialise_hooks(&path, true).unwrap(), Change::Created);
    let doc = read_json(&path);
    assert_eq!(
        commands(&doc, "PreToolUse"),
        ["ivar guard --provider codex"]
    );
    assert_eq!(
        commands(&doc, "UserPromptSubmit"),
        ["ivar memory capture --provider codex || true"]
    );

    assert_eq!(materialise_hooks(&path, true).unwrap(), Change::Unchanged);
}

#[test]
fn turning_capture_off_removes_only_the_capture_hooks() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/hooks.json");
    materialise_hooks(&path, true).unwrap();

    assert_eq!(materialise_hooks(&path, false).unwrap(), Change::Updated);

    let doc = read_json(&path);
    assert!(doc["hooks"].get("UserPromptSubmit").is_none());
    assert_eq!(
        commands(&doc, "PreToolUse"),
        ["ivar guard --provider codex"]
    );
}

#[test]
fn the_users_hooks_survive_materialise_and_removal() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/hooks.json");
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    // A user's handler inside a group that ivar's handler shares, one in its
    // own group, and an event ivar does not use.
    fs::write_text(
        &path,
        r#"{
  "hooks": {
    "PreToolUse": [
      {"matcher": "Bash", "hooks": [
        {"type": "command", "command": "my-linter"},
        {"type": "command", "command": "ivar guard --provider codex"}
      ]}
    ],
    "Stop": [{"hooks": [{"type": "command", "command": "notify-me"}]}]
  },
  "other": 1
}"#,
    )
    .unwrap();

    materialise_hooks(&path, false).unwrap();
    let doc = read_json(&path);
    assert_eq!(
        commands(&doc, "PreToolUse"),
        ["my-linter", "ivar guard --provider codex"]
    );
    assert_eq!(commands(&doc, "Stop"), ["notify-me"]);
    assert_eq!(doc["other"], 1);
    assert_eq!(materialise_hooks(&path, false).unwrap(), Change::Unchanged);

    assert_eq!(remove_hooks(&path).unwrap(), Change::Removed);
    let doc = read_json(&path);
    assert_eq!(commands(&doc, "PreToolUse"), ["my-linter"]);
    assert_eq!(commands(&doc, "Stop"), ["notify-me"]);
    assert!(doc["hooks"].get("SessionStart").is_none());
    assert_eq!(doc["other"], 1);
}

#[test]
fn removal_deletes_a_hooks_file_that_held_only_ivar_hooks() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/hooks.json");
    materialise_hooks(&path, true).unwrap();

    assert_eq!(remove_hooks(&path).unwrap(), Change::Removed);
    assert!(!path.exists());
    assert_eq!(remove_hooks(&path).unwrap(), Change::Unchanged);
}

#[test]
fn a_hooks_file_that_is_not_an_object_is_refused() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/hooks.json");
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(&path, "[1]").unwrap();

    assert!(materialise_hooks(&path, true).is_err());
    assert_eq!(fs::read_text(&path).unwrap().unwrap(), "[1]");
}

// -- config.toml: the user's bytes around ivar's tables ---------------------

fn write(path: &Utf8Path, text: &str) {
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(path, text).unwrap();
}

fn read(path: &Utf8Path) -> String {
    fs::read_text(path).unwrap().unwrap()
}

/// A comment the user wrote just above an ivar table parses into that
/// table's prefix, next to the owner marker; it must outlive the table.
#[test]
fn a_comment_above_an_ivar_table_survives_resync_drop_and_removal() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    write(&path, "model = \"gpt-5\"\n");
    materialise_mcp(&path, &[local("ivar")], &hall()).unwrap();
    let synced = read(&path).replace(
        "# managed by ivar (hall: acme)",
        "# my note about the servers\n# managed by ivar (hall: acme)",
    );
    write(&path, &synced);

    assert_eq!(
        materialise_mcp(&path, &[local("ivar")], &hall()).unwrap(),
        Change::Unchanged
    );
    assert_eq!(read(&path), synced);

    materialise_mcp(&path, &[], &hall()).unwrap();
    let dropped = read(&path);
    assert!(dropped.contains("# my note about the servers"), "{dropped}");
    assert!(!dropped.contains("acme-ivar"), "{dropped}");

    write(&path, &synced);
    remove_hall_servers(&path, &hall()).unwrap();
    let removed = read(&path);
    assert!(removed.contains("# my note about the servers"), "{removed}");
    assert!(!removed.contains("acme-ivar"), "{removed}");
}

#[test]
fn a_comment_between_ivar_tables_stays_in_place_when_one_goes() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    write(
        &path,
        "[mcp_servers.mine]\ncommand = \"m\"\n\n# managed by ivar (hall: acme)\n[mcp_servers.acme-a]\ncommand = \"a\"\n\n# between a and b\n# managed by ivar (hall: acme)\n[mcp_servers.acme-b]\ncommand = \"b\"\n\n[profiles.fast]\nmodel = \"x\"\n",
    );

    materialise_mcp(&path, &[local("a")], &hall()).unwrap();

    let text = read(&path);
    assert!(!text.contains("acme-b"), "{text}");
    let comment = text.find("# between a and b").expect(&text);
    let profiles = text.find("[profiles.fast]").unwrap();
    assert!(
        text.find("[mcp_servers.acme-a]").unwrap() < comment && comment < profiles,
        "{text}"
    );
}

#[test]
fn an_explicit_mcp_servers_header_survives() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    let user = "# servers\n[mcp_servers]\n\n[mcp_servers.mine]\ncommand = \"m\"\n";
    write(&path, user);

    materialise_mcp(&path, &[local("ivar")], &hall()).unwrap();
    let synced = read(&path);
    assert!(synced.starts_with("# servers\n[mcp_servers]\n"), "{synced}");
    assert!(synced.contains("[mcp_servers.acme-ivar]"), "{synced}");

    remove_hall_servers(&path, &hall()).unwrap();
    assert_eq!(read(&path), user);
}

#[test]
fn an_explicit_empty_mcp_servers_header_is_kept_when_ivar_leaves() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    let user = "model = \"gpt-5\"\n\n# none yet\n[mcp_servers]\n";
    write(&path, user);

    materialise_mcp(&path, &[local("ivar")], &hall()).unwrap();
    materialise_mcp(&path, &[], &hall()).unwrap();

    assert_eq!(read(&path), user);
}

/// A server the user wrote under the name ivar would give a hall server is
/// never overwritten: the sync is refused and the file left as it was.
#[test]
fn a_user_server_under_an_ivar_name_is_refused_not_overwritten() {
    let (_guard, dir) = utf8_temp_dir();
    let path = dir.join(".codex/config.toml");
    let user = "[mcp_servers.acme-ivar]\ncommand = \"mine\"\n";
    write(&path, user);

    let error = materialise_mcp(&path, &[local("ivar")], &hall()).unwrap_err();

    assert!(
        matches!(&error, Error::CodexServerConflict { name, .. } if name == "acme-ivar"),
        "{error:?}"
    );
    assert_eq!(read(&path), user);
    let failure: crate::error::Failure = error.into();
    assert_eq!(failure.code, "harness.codex_server_conflict");
}
