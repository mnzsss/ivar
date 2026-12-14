#![allow(clippy::unwrap_used)]

use camino::Utf8Path;

use super::walk;
use crate::store::layout::Layout;
use crate::test_support::hall_root;

fn write(path: &Utf8Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
fn synced_plugins_use_merged_settings_and_default_to_enabled() {
    let (_hall, root) = hall_root();
    let (_user, home) = hall_root();
    let bucket = home.join(".claude/plugins/synced/account");
    write(
        &bucket.join("manifest.json"),
        r#"{"plugins":[{"name":"off"},{"name":"on"},{"name":"unlisted"},{"name":"invalid"}]}"#,
    );
    for name in ["off", "on", "unlisted", "invalid"] {
        write(&bucket.join(format!("{name}/skills/{name}/SKILL.md")), name);
    }
    write(
        &home.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"off@synced":true,"on@synced":false,"invalid@synced":"false"}}"#,
    );
    write(
        &root.join(".claude/settings.json"),
        r#"{"enabledPlugins":{"off@synced":false,"on@synced":false}}"#,
    );
    write(
        &root.join(".claude/settings.local.json"),
        r#"{"enabledPlugins":{"on@synced":true}}"#,
    );

    let scan = walk(&Layout::at(root), &[], Some(&home));
    let has_skill = |name| {
        scan.items.iter().any(|item| {
            item.source
                .origin
                .ends_with(&format!("/skills/{name}/SKILL.md"))
        })
    };
    assert!(!has_skill("off"));
    assert!(has_skill("on"));
    assert!(has_skill("unlisted"));
    assert!(has_skill("invalid"));
}

#[test]
fn plugin_skills_are_limited_to_default_and_declared_paths() {
    let (_hall, root) = hall_root();
    let (_user, home) = hall_root();
    let bucket = home.join(".claude/plugins/synced/account");
    write(
        &bucket.join("manifest.json"),
        r#"{"plugins":[{"name":"p"}]}"#,
    );
    let plugin = bucket.join("p");
    write(
        &plugin.join(".claude-plugin/plugin.json"),
        r#"{"skills":["./extra","extra/nested","extra","direct/SKILL.md","../outside"]}"#,
    );
    for path in [
        "skills/core/SKILL.md",
        "extra/nested/SKILL.md",
        "direct/SKILL.md",
        "direct/undeclared/SKILL.md",
        ".openclaw/skills/copied/SKILL.md",
        "../outside/SKILL.md",
    ] {
        write(&plugin.join(path), path);
    }

    let scan = walk(&Layout::at(root), &[], Some(&home));
    assert!(scan.exclusions.is_empty(), "{:?}", scan.exclusions);
    let mut found: Vec<_> = scan
        .items
        .iter()
        .filter_map(|item| {
            item.source
                .origin
                .split_once("/account/p/")
                .map(|(_, path)| path)
        })
        .collect();
    found.sort_unstable();
    assert_eq!(
        found,
        [
            "direct/SKILL.md",
            "extra/nested/SKILL.md",
            "skills/core/SKILL.md"
        ]
    );
}

#[test]
fn only_a_valid_manifest_extends_the_default_skill_dir() {
    let (_hall, root) = hall_root();
    let (_user, home) = hall_root();
    let bucket = home.join(".claude/plugins/synced/account");
    write(
        &bucket.join("manifest.json"),
        r#"{"plugins":[{"name":"p"}]}"#,
    );
    let plugin = bucket.join("p");
    write(&plugin.join("skills/core/SKILL.md"), "core");
    write(&plugin.join("extra/SKILL.md"), "extra");
    let manifest = plugin.join(".claude-plugin/plugin.json");
    let layout = Layout::at(root);
    for (contents, count) in [
        (None, 1),
        (Some("not json"), 1),
        (Some(r#"{"skills":["extra",42]}"#), 1),
        (Some(r#"{"skills":"./extra"}"#), 2),
    ] {
        if let Some(contents) = contents {
            write(&manifest, contents);
        }
        let scan = walk(&layout, &[], Some(&home));
        assert!(scan.exclusions.is_empty(), "{:?}", scan.exclusions);
        assert_eq!(scan.items.len(), count, "{contents:?}");
    }
}

#[cfg(unix)]
#[test]
fn plugin_walk_reports_directory_and_skill_links_leaving_the_plugin() {
    use super::Why;
    use std::os::unix::fs::symlink;

    let (_hall, root) = hall_root();
    let (_user, home) = hall_root();
    let bucket = home.join(".claude/plugins/synced/account");
    write(
        &bucket.join("manifest.json"),
        r#"{"plugins":[{"name":"p"}]}"#,
    );
    let plugin = bucket.join("p");
    let outside = home.join("outside");
    write(&outside.join("SKILL.md"), "outside");
    write(&plugin.join("skills/core/SKILL.md"), "core");
    let dir_link = plugin.join("skills/dir");
    let file_link = plugin.join("skills/SKILL.md");
    symlink(&outside, &dir_link).unwrap();
    symlink(outside.join("SKILL.md"), &file_link).unwrap();
    symlink(plugin.join("skills/core"), plugin.join("skills/internal")).unwrap();

    let scan = walk(&Layout::at(root), &[], Some(&home));
    assert_eq!(scan.items.len(), 1);
    assert_eq!(scan.exclusions.len(), 2, "{:?}", scan.exclusions);
    for link in [dir_link, file_link] {
        assert!(
            scan.exclusions
                .iter()
                .any(|e| e.why == Why::OutsideRoots && e.path == link.as_str())
        );
    }
}
