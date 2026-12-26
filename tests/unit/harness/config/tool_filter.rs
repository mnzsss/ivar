#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use super::*;
use camino::Utf8Path;

fn hall() -> HallName {
    HallName::new("acme").unwrap()
}

fn dir() -> (tempfile::TempDir, camino::Utf8PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = camino::Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
    (dir, path)
}

fn rules(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

const DROP: &str = "mcp__acme-docs__drop";
const DELETE: &str = "mcp__acme-docs__delete";

fn record(root: &Utf8Path) -> camino::Utf8PathBuf {
    root.join("ivar/tool-filters.json")
}

fn read(path: &Utf8Path) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn try_apply(path: &Utf8Path, items: &[&str]) -> Result<Change, Error> {
    let record = record(path.parent().unwrap());
    materialise_claude_tool_filters(path, &record, &hall(), &rules(items))
}

fn apply(path: &Utf8Path, items: &[&str]) -> Change {
    try_apply(path, items).unwrap()
}

#[test]
fn the_rules_land_in_permissions_deny_and_everything_else_survives() {
    let (_d, root) = dir();
    let path = root.join("settings.local.json");
    std::fs::write(
        &path,
        r#"{"permissions":{"allow":["Read"],"deny":["Bash(rm:*)"]},"model":"opus"}"#,
    )
    .unwrap();

    assert_eq!(apply(&path, &[DELETE, DROP]), Change::Updated);

    assert_eq!(
        read(&path),
        serde_json::json!({
            "model": "opus",
            "permissions": {"allow": ["Read"], "deny": ["Bash(rm:*)", DELETE, DROP]}
        })
    );
    assert_eq!(read(&record(&root)), serde_json::json!([DELETE, DROP]));
}

#[test]
fn only_the_recorded_rules_are_replaced() {
    let (_d, root) = dir();
    let path = root.join("settings.local.json");
    apply(&path, &[DROP]);
    // The person denies another tool of the same hall through `/permissions`.
    let mine = "mcp__acme-docs__mine";
    let mut doc = read(&path);
    doc["permissions"]["deny"] = serde_json::json!([DROP, mine]);
    std::fs::write(&path, doc.to_string()).unwrap();

    apply(&path, &[DELETE]);

    assert_eq!(
        read(&path)["permissions"]["deny"],
        serde_json::json!([mine, DELETE])
    );
    assert_eq!(read(&record(&root)), serde_json::json!([DELETE]));
    apply(&path, &[]);
    assert_eq!(
        read(&path)["permissions"]["deny"],
        serde_json::json!([mine])
    );
    assert!(!record(&root).exists());
}

#[test]
fn a_rule_the_person_already_had_is_never_recorded_or_removed() {
    let (_d, root) = dir();
    let path = root.join("settings.local.json");
    let original = format!(r#"{{"permissions":{{"deny":["{DROP}"]}}}}"#);
    std::fs::write(&path, &original).unwrap();

    assert_eq!(apply(&path, &[DROP]), Change::Unchanged);
    assert!(!record(&root).exists());
    assert_eq!(apply(&path, &[]), Change::Unchanged);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}

#[test]
fn without_a_readable_record_an_old_rule_stays() {
    for broken in [None, Some("not json"), Some(r#"{"a":1}"#)] {
        let (_d, root) = dir();
        let path = root.join("settings.local.json");
        apply(&path, &[DROP]);
        match broken {
            None => std::fs::remove_file(record(&root)).unwrap(),
            Some(text) => std::fs::write(record(&root), text).unwrap(),
        }

        assert_eq!(apply(&path, &[]), Change::Unchanged, "{broken:?}");
        apply(&path, &[DELETE]);

        assert_eq!(
            read(&path)["permissions"]["deny"],
            serde_json::json!([DROP, DELETE]),
            "{broken:?}"
        );
        assert_eq!(read(&record(&root)), serde_json::json!([DELETE]));
    }
}

#[test]
fn removing_every_filter_restores_the_users_file_byte_for_byte() {
    let (_d, root) = dir();
    let path = root.join("settings.local.json");
    let original = json::to_canonical_string(&serde_json::json!({
        "permissions": {"allow": ["Read"]},
        "env": {"A": "1"}
    }))
    .unwrap();
    std::fs::write(&path, &original).unwrap();

    apply(&path, &[DROP]);
    assert_ne!(std::fs::read_to_string(&path).unwrap(), original);
    apply(&path, &[]);

    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}

#[test]
fn a_file_only_ivar_wrote_goes_away_with_its_filters_and_is_not_rewritten_when_current() {
    let (_d, root) = dir();
    let path = root.join("settings.local.json");
    assert_eq!(apply(&path, &[]), Change::Unchanged);
    assert!(!path.exists());
    assert_eq!(apply(&path, &[DROP]), Change::Created);
    assert_eq!(apply(&path, &[DROP]), Change::Unchanged);
    assert_eq!(apply(&path, &[]), Change::Removed);
    assert!(!path.exists());
    assert!(!record(&root).exists());
}

#[test]
fn this_halls_legacy_disallowed_tools_entries_are_removed() {
    let (_d, root) = dir();
    let path = root.join("settings.local.json");
    std::fs::write(
        &path,
        r#"{"disallowedTools":["Bash(rm:*)","mcp__acme-docs__old","mcp__other-docs__x"]}"#,
    )
    .unwrap();
    apply(&path, &[]);
    assert_eq!(
        read(&path),
        serde_json::json!({"disallowedTools": ["Bash(rm:*)", "mcp__other-docs__x"]})
    );

    // An emptied key goes, and a file with nothing left goes with it.
    std::fs::write(
        &path,
        r#"{"disallowedTools":["mcp__acme-docs__old"],"model":"opus"}"#,
    )
    .unwrap();
    apply(&path, &[]);
    assert_eq!(read(&path), serde_json::json!({"model": "opus"}));

    std::fs::write(&path, r#"{"disallowedTools":["mcp__acme-docs__old"]}"#).unwrap();
    assert_eq!(apply(&path, &[]), Change::Removed);
    assert!(!path.exists());
}

#[test]
fn a_file_that_needs_no_change_keeps_its_bytes() {
    let (_d, root) = dir();
    let path = root.join("settings.local.json");
    let original = r#"{"permissions":{"deny":[]},  "disallowedTools":["Bash(rm:*)"]}"#;
    std::fs::write(&path, original).unwrap();

    assert_eq!(apply(&path, &[]), Change::Unchanged);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}

#[test]
fn a_shape_ivar_cannot_edit_is_refused_without_changing_the_file() {
    for original in [
        r#"[]"#,
        r#"{"permissions":"x"}"#,
        r#"{"permissions":{"deny":"x"}}"#,
        r#"{"disallowedTools":"x"}"#,
        r#"{"disallowedTools":["mcp__acme-docs__old"],"permissions":[]}"#,
    ] {
        let (_d, root) = dir();
        let path = root.join("settings.local.json");
        std::fs::write(&path, original).unwrap();

        assert!(try_apply(&path, &[DROP]).is_err(), "{original}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(!record(&root).exists());
    }
}

#[test]
fn a_record_that_cannot_be_written_leaves_the_settings_alone() {
    let (_d, root) = dir();
    let path = root.join("settings.local.json");
    let original = r#"{"model":"opus"}"#;
    std::fs::write(&path, original).unwrap();
    // A file where the record's dir goes.
    std::fs::write(root.join("ivar"), "").unwrap();

    assert!(try_apply(&path, &[DROP]).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

    std::fs::remove_file(root.join("ivar")).unwrap();
    apply(&path, &[DROP]);
    apply(&path, &[]);
    assert_eq!(read(&path), serde_json::json!({"model": "opus"}));
}

#[cfg(unix)]
#[test]
fn settings_that_cannot_be_written_leave_the_record_as_it_was() {
    use std::os::unix::fs::PermissionsExt;

    let (_d, root) = dir();
    let locked = root.join("locked");
    std::fs::create_dir(&locked).unwrap();
    let path = locked.join("settings.local.json");
    let record = record(&root);
    materialise_claude_tool_filters(&path, &record, &hall(), &rules(&[DROP])).unwrap();
    let mode = |bits| std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(bits));
    mode(0o500).unwrap();
    // Root writes into a read-only dir anyway, so there is nothing to observe.
    if std::fs::write(locked.join("probe"), "").is_err() {
        let result = materialise_claude_tool_filters(&path, &record, &hall(), &rules(&[DELETE]));

        assert!(result.is_err());
        assert_eq!(read(&record), serde_json::json!([DROP]));
    }
    mode(0o700).unwrap();
}

mod codex {
    use super::*;
    use crate::domain::context::profile::Selection;
    use crate::domain::context::tool_filter::ServerFilter;
    use crate::harness::config::materialise_codex_tool_filters;

    fn filter(server: &str, selection: Selection) -> ServerFilter {
        ServerFilter {
            server: server.to_owned(),
            selection,
        }
    }

    #[test]
    fn deny_and_allow_lists_land_on_their_own_servers_and_read_back() {
        let (_d, root) = dir();
        let path = root.join("config.toml");
        let user = "# mine\nmodel = \"o3\"\n\n[mcp_servers.other]\ncommand = \"x\"\n\n[mcp_servers.acme-docs]\nurl = \"u\"\n\n[mcp_servers.acme-db]\nurl = \"v\"\n";
        std::fs::write(&path, user).unwrap();

        materialise_codex_tool_filters(
            &path,
            &hall(),
            &[
                filter("acme-docs", Selection::Deny(vec!["drop".into()])),
                filter("acme-db", Selection::Allow(vec!["read".into()])),
            ],
        )
        .unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        let doc: toml_edit::DocumentMut = text.parse().unwrap();
        let servers = &doc["mcp_servers"];
        assert_eq!(
            servers["acme-docs"]["disabled_tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap())
                .collect::<Vec<_>>(),
            ["drop"]
        );
        // A deny list excludes only what it names: no allow list appears.
        assert!(servers["acme-docs"].get("enabled_tools").is_none());
        assert_eq!(
            servers["acme-db"]["enabled_tools"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        assert!(servers["acme-db"].get("disabled_tools").is_none());
        assert!(text.starts_with(user.trim_end_matches('\n').split("\n\n").next().unwrap()));
    }

    #[test]
    fn clearing_the_filters_restores_the_users_file_byte_for_byte() {
        let (_d, root) = dir();
        let path = root.join("config.toml");
        let user = "# mine\nmodel = \"o3\"\n\n[mcp_servers.other]\ncommand = \"x\"\n\n[mcp_servers.acme-docs]\nurl = \"u\"\n";
        std::fs::write(&path, user).unwrap();

        materialise_codex_tool_filters(
            &path,
            &hall(),
            &[filter("acme-docs", Selection::Deny(vec!["drop".into()]))],
        )
        .unwrap();
        materialise_codex_tool_filters(&path, &hall(), &[]).unwrap();

        assert_eq!(std::fs::read_to_string(&path).unwrap(), user);
    }

    #[test]
    fn a_server_the_config_does_not_define_gets_no_bare_table() {
        let (_d, root) = dir();
        let path = root.join("config.toml");
        let f = [filter("acme-docs", Selection::Deny(vec!["drop".into()]))];
        assert_eq!(
            materialise_codex_tool_filters(&path, &hall(), &f).unwrap(),
            Change::Unchanged
        );
        assert!(!path.exists());
    }
}
