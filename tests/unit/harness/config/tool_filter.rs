#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use super::*;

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

#[test]
fn the_rules_read_back_and_other_settings_survive_untouched() {
    let (_d, root) = dir();
    let path = root.join("settings.local.json");
    std::fs::write(
        &path,
        r#"{"disallowedTools":["Bash(rm:*)","mcp__acme-docs__old"],"model":"opus"}"#,
    )
    .unwrap();

    materialise_claude_tool_filters(
        &path,
        &hall(),
        &rules(&["mcp__acme-docs__drop", "mcp__acme-docs__delete"]),
    )
    .unwrap();

    let doc: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(doc["model"], "opus");
    assert_eq!(
        doc["disallowedTools"],
        serde_json::json!([
            "Bash(rm:*)",
            "mcp__acme-docs__drop",
            "mcp__acme-docs__delete"
        ])
    );
}

#[test]
fn removing_every_filter_restores_the_users_file_byte_for_byte() {
    let (_d, root) = dir();
    let path = root.join("settings.local.json");
    let original = json::to_canonical_string(&serde_json::json!({
        "disallowedTools": ["Bash(rm:*)"],
        "env": {"A": "1"}
    }))
    .unwrap();
    std::fs::write(&path, &original).unwrap();

    materialise_claude_tool_filters(&path, &hall(), &rules(&["mcp__acme-docs__drop"])).unwrap();
    assert_ne!(std::fs::read_to_string(&path).unwrap(), original);
    materialise_claude_tool_filters(&path, &hall(), &[]).unwrap();

    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
}

#[test]
fn a_file_only_ivar_wrote_goes_away_with_its_filters_and_is_not_rewritten_when_current() {
    let (_d, root) = dir();
    let path = root.join("settings.local.json");
    let r = rules(&["mcp__acme-docs__drop"]);
    assert_eq!(
        materialise_claude_tool_filters(&path, &hall(), &r).unwrap(),
        Change::Created
    );
    assert_eq!(
        materialise_claude_tool_filters(&path, &hall(), &r).unwrap(),
        Change::Unchanged
    );
    assert_eq!(
        materialise_claude_tool_filters(&path, &hall(), &[]).unwrap(),
        Change::Removed
    );
    assert!(!path.exists());
}

#[test]
fn a_disallowed_tools_that_is_not_an_array_is_refused() {
    let (_d, root) = dir();
    let path = root.join("settings.local.json");
    std::fs::write(&path, r#"{"disallowedTools":"x"}"#).unwrap();
    assert!(materialise_claude_tool_filters(&path, &hall(), &rules(&["mcp__acme-d__t"])).is_err());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        r#"{"disallowedTools":"x"}"#
    );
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
        let user = "# mine\nmodel = \"o3\"\n\n[mcp_servers.other]\ncommand = \"x\"\n";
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
        let user = "# mine\nmodel = \"o3\"\n\n[mcp_servers.other]\ncommand = \"x\"\n";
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
    fn a_file_only_ivar_wrote_is_removed_with_its_last_filter() {
        let (_d, root) = dir();
        let path = root.join("config.toml");
        let f = [filter("acme-docs", Selection::Deny(vec!["drop".into()]))];
        assert_eq!(
            materialise_codex_tool_filters(&path, &hall(), &f).unwrap(),
            Change::Created
        );
        assert_eq!(
            materialise_codex_tool_filters(&path, &hall(), &f).unwrap(),
            Change::Unchanged
        );
        assert_eq!(
            materialise_codex_tool_filters(&path, &hall(), &[]).unwrap(),
            Change::Removed
        );
        assert!(!path.exists());
    }
}
