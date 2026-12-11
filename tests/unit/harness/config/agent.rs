#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use super::*;
use crate::domain::context::profile::Selection;
use crate::domain::context::tool_filter::ServerFilter;

fn agent(filters: Vec<ServerFilter>) -> Agent {
    Agent {
        name: "ivar-lean".into(),
        profile: "lean".into(),
        description: "profile `lean`".into(),
        policy: "<!-- ivar:policy:start -->\nP\n<!-- ivar:policy:end -->\n\n".into(),
        skills: None,
        filters,
        unexpressed: Vec::new(),
    }
}

fn deny(server: &str, tools: &[&str]) -> ServerFilter {
    ServerFilter {
        server: server.into(),
        selection: Selection::Deny(tools.iter().map(|t| (*t).to_owned()).collect()),
    }
}

fn dir() -> (tempfile::TempDir, Utf8PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).unwrap();
    (dir, path)
}

#[test]
fn a_claude_agent_has_frontmatter_the_denied_tools_and_the_policy() {
    let (text, unsupported) = claude(&agent(vec![deny("acme-docs", &["drop", "b"])]));

    assert!(text.starts_with("---\nname: \"ivar-lean\"\n"), "{text}");
    assert!(text.contains(r#"disallowedTools: ["mcp__acme-docs__b","mcp__acme-docs__drop"]"#));
    assert!(text.contains("ivar:generated profile=\"lean\""));
    assert!(text.contains("\nP\n"));
    assert!(unsupported.is_empty());
}

#[test]
fn a_claude_allow_list_is_reported_and_not_written() {
    let allow = ServerFilter {
        server: "acme-docs".into(),
        selection: Selection::Allow(vec!["read".into()]),
    };
    let (text, unsupported) = claude(&agent(vec![allow]));

    assert_eq!(unsupported, ["acme-docs"]);
    assert!(!text.contains("disallowedTools") && !text.contains("read"));
}

#[test]
fn a_codex_agent_is_valid_toml_with_tool_lists_and_disabled_skills() {
    let allow = ServerFilter {
        server: "acme-docs".into(),
        selection: Selection::Allow(vec!["read".into()]),
    };
    let text = codex(
        &agent(vec![allow, deny("acme-wiki", &["x"])]),
        &[Utf8PathBuf::from("/v/.agents/skills/s/SKILL.md")],
    );

    let doc: toml_edit::DocumentMut = text.parse().unwrap();
    assert_eq!(doc["name"].as_str(), Some("ivar-lean"));
    assert!(
        doc["developer_instructions"]
            .as_str()
            .unwrap()
            .contains("\nP\n")
    );
    assert_eq!(
        doc["mcp_servers"]["acme-docs"]["enabled_tools"][0].as_str(),
        Some("read")
    );
    assert_eq!(
        doc["mcp_servers"]["acme-wiki"]["disabled_tools"][0].as_str(),
        Some("x")
    );
    let skill = &doc["skills"]["config"][0];
    assert_eq!(skill["path"].as_str(), Some("/v/.agents/skills/s/SKILL.md"));
    assert_eq!(skill["enabled"].as_bool(), Some(false));
    assert!(text.starts_with("# ivar:generated"));
}

#[test]
fn sync_only_touches_ivar_files_it_marked() {
    let (_d, root) = dir();
    let ours = |n: &str| (n.to_owned(), format!("{MD_MARKER} profile=\"x\" -->\n{n}"));
    files_in(&root, &[("mine.md", "user"), ("ivar-mine.md", "user too")]);

    let first = sync(&root, "md", &[ours("ivar-a"), ours("ivar-b")]).unwrap();
    assert_eq!(first.written, ["ivar-a", "ivar-b"]);
    let second = sync(&root, "md", &[ours("ivar-a")]).unwrap();

    assert_eq!(second.removed, ["ivar-b"]);
    assert!(second.written.is_empty());
    assert!(!root.join("ivar-b.md").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("mine.md")).unwrap(),
        "user"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("ivar-mine.md")).unwrap(),
        "user too"
    );
}

#[test]
fn sync_keeps_a_user_file_under_the_name_of_a_profile_agent() {
    let (_d, root) = dir();
    files_in(&root, &[("ivar-a.md", "user")]);

    let synced = sync(
        &root,
        "md",
        &[("ivar-a".into(), format!("{MD_MARKER} -->\n"))],
    )
    .unwrap();

    assert_eq!(synced.conflicts, ["ivar-a"]);
    assert_eq!(
        std::fs::read_to_string(root.join("ivar-a.md")).unwrap(),
        "user"
    );
}

fn files_in(root: &Utf8Path, files: &[(&str, &str)]) {
    for (name, text) in files {
        std::fs::write(root.join(name), text).unwrap();
    }
}
