//! Unit tests for `crate::action::context`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::str_to_string
)]

use camino::{Utf8Path, Utf8PathBuf};

use super::diff::{self, DiffInput};
use super::forget::{self, ForgetInput};
use super::inspect::{InspectInput, inspect};
use super::scan::{self, MAX_FILE_BYTES, Why};
use crate::action::Ctx;
use crate::domain::context::SourceClass;
use crate::error::WriteHuman;
use crate::store::layout::Layout;
use crate::test_support::{hall_root, seeded_hall};

mod live_catalogs;
mod saved_inventories;

fn write(path: &Utf8Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn origins(scan: &scan::Scan) -> Vec<String> {
    scan.items.iter().map(|i| i.source.origin.clone()).collect()
}

/// An installed plugin shipping one skill, enabled or not in user settings.
fn install_plugin(home: &Utf8Path, id: &str, skill: &str, enabled: bool) {
    let dir = home.join(format!(".claude/plugins/cache/{skill}"));
    write(
        &dir.join(format!("skills/{skill}/SKILL.md")),
        &format!("---\nname: {skill}\n---\nBody\n"),
    );
    let record = serde_json::json!({"plugins": {id: [{"installPath": dir.as_str()}]}});
    write(
        &home.join(".claude/plugins/installed_plugins.json"),
        &record.to_string(),
    );
    let settings = serde_json::json!({"enabledPlugins": {id: enabled}});
    write(&home.join(".claude/settings.json"), &settings.to_string());
}

const POLICY: &str =
    "<!-- ivar:policy:start -->\nNever force-push.\n<!-- ivar:policy:end -->\n\nHall notes.\n";

#[test]
fn a_hall_with_an_explicit_policy_block_yields_policy_and_instruction_sources() {
    let (_g, root) = hall_root();
    write(&root.join("HALL.md"), POLICY);

    let scan = scan::walk(&Layout::at(root), &[], None);

    let classes: Vec<_> = scan.items.iter().map(|i| i.source.class).collect();
    assert!(classes.contains(&SourceClass::Policy));
    assert!(classes.contains(&SourceClass::Instruction));
}

#[test]
fn a_generated_copy_and_its_source_are_one_source_with_derived_from() {
    let (_g, root) = hall_root();
    write(&root.join("HALL.md"), POLICY);
    write(&root.join("CLAUDE.md"), POLICY);

    let (_h, home) = hall_root();
    let scan = scan::walk(&Layout::at(root), &[], Some(&home));
    let copy = scan
        .items
        .iter()
        .find(|i| i.source.origin == "CLAUDE.md")
        .unwrap();

    assert!(copy.source.derived_from.is_some());
}

#[test]
fn a_skill_is_measured_as_a_catalog_entry_and_a_body() {
    let (_g, root) = hall_root();
    write(
        &root.join(".ivar/skills/demo/SKILL.md"),
        "---\nname: demo\ndescription: d\n---\nThe body.\n",
    );

    let scan = scan::walk(&Layout::at(root), &[], None);

    let skill = scan
        .items
        .iter()
        .find(|i| i.source.class == SourceClass::Skill)
        .unwrap();
    assert_eq!(skill.parts.len(), 2);
    assert!(skill.parts[0].1.contains("description: d"));
    assert_eq!(skill.parts[1].1, "The body.\n");
}

#[test]
fn repo_instruction_files_carry_the_repo_scope() {
    let (_g, root) = hall_root();
    let worktree = root.join(".ivar/repos/api/main");
    write(&worktree.join("AGENTS.md"), "Repo rules.\n");

    let scan = scan::walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);

    let item = scan
        .items
        .iter()
        .find(|i| i.source.origin == "api/AGENTS.md")
        .unwrap();
    assert_eq!(item.source.scope.to_string(), "repo:api");
}

#[test]
fn user_level_skills_plugins_and_parent_files_are_external() {
    let (_g, outer) = hall_root();
    write(&outer.join("AGENTS.md"), "Parent rules.\n");
    let hall = outer.join("hall");
    std::fs::create_dir_all(&hall).unwrap();
    let (_h, home) = hall_root();
    write(
        &home.join(".claude/skills/mine/SKILL.md"),
        "---\nname: mine\n---\nBody\n",
    );
    install_plugin(&home, "p@m", "theirs", true);

    let scan = scan::walk(&Layout::at(hall), &[], Some(&home));

    let external: Vec<_> = scan
        .items
        .iter()
        .filter(|i| i.source.class == SourceClass::External)
        .collect();
    assert!(
        external
            .iter()
            .any(|i| i.source.origin.ends_with("AGENTS.md"))
    );
    assert!(external.iter().any(|i| i.source.origin.contains("mine")));
    assert!(external.iter().any(|i| i.source.origin.contains("theirs")));
}

#[test]
fn imports_are_followed_four_levels_and_the_fifth_is_an_exclusion() {
    let (_g, root) = hall_root();
    write(&root.join("HALL.md"), "Hall.\n");
    let worktree = root.join(".ivar/repos/api/main");
    write(&worktree.join("AGENTS.md"), "@l1.md\n");
    for level in 1..=5 {
        write(
            &worktree.join(format!("l{level}.md")),
            &format!("@l{}.md\n", level + 1),
        );
    }
    write(&worktree.join("l6.md"), "end\n");

    let scan = scan::walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);

    assert!(scan.exclusions.iter().any(|e| e.why == Why::ImportDepth));
    assert!(origins(&scan).iter().any(|o| o.ends_with("@l1.md")));
    assert!(!origins(&scan).iter().any(|o| o.ends_with("@l5.md@l6.md")));
}

#[test]
fn an_import_cycle_is_an_exclusion_not_a_loop() {
    let (_g, root) = hall_root();
    let worktree = root.join(".ivar/repos/api/main");
    write(&worktree.join("AGENTS.md"), "@a.md\n");
    write(&worktree.join("a.md"), "@AGENTS.md\n");

    let scan = scan::walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);

    assert!(scan.exclusions.iter().any(|e| e.why == Why::Cycle));
}

#[test]
fn a_file_imported_after_it_was_loaded_is_not_an_exclusion() {
    let (_g, root) = hall_root();
    let worktree = root.join(".ivar/repos/api/main");
    write(&worktree.join("AGENTS.md"), "Rules.\n");
    write(&worktree.join("CLAUDE.md"), "@AGENTS.md\n");

    let scan = scan::walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);

    assert!(scan.exclusions.is_empty());
    assert_eq!(origins(&scan), ["api/AGENTS.md", "api/CLAUDE.md"]);
}

#[test]
fn a_hostile_fixture_gives_a_partial_result_and_never_reads_outside_the_roots() {
    let (_g, root) = hall_root();
    let (_o, outside) = hall_root();
    write(&outside.join("secret.md"), "TOP-SECRET-OUTSIDE\n");
    write(&root.join("HALL.md"), "Hall.\n");
    let worktree = root.join(".ivar/repos/api/main");
    write(
        &worktree.join("AGENTS.md"),
        "@../../../../../escape.md\n@link.md\n@huge.md\n",
    );
    std::os::unix::fs::symlink(outside.join("secret.md"), worktree.join("link.md")).unwrap();
    write(
        &worktree.join("huge.md"),
        &"x".repeat(usize::try_from(MAX_FILE_BYTES).unwrap() + 1),
    );

    let scan = scan::walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);

    assert!(scan.exclusions.iter().any(|e| e.why == Why::OutsideRoots));
    assert!(scan.exclusions.iter().any(|e| e.why == Why::TooLarge));
    let everything: String = scan
        .items
        .iter()
        .flat_map(|i| i.parts.iter().map(|(_, t)| t.clone()))
        .collect();
    assert!(!everything.contains("TOP-SECRET-OUTSIDE"));
    assert!(scan.items.iter().any(|i| i.source.origin == "HALL.md"));
}

#[cfg(unix)]
#[test]
fn an_unreadable_file_is_an_exclusion() {
    use std::os::unix::fs::PermissionsExt;
    let (_g, root) = hall_root();
    let worktree = root.join(".ivar/repos/api/main");
    write(&worktree.join("AGENTS.md"), "@locked.md\n");
    write(&worktree.join("locked.md"), "no\n");
    std::fs::set_permissions(
        worktree.join("locked.md"),
        std::fs::Permissions::from_mode(0o000),
    )
    .unwrap();
    if std::fs::read(worktree.join("locked.md")).is_ok() {
        return; // running as root: the mode does not bite
    }

    let scan = scan::walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);

    assert!(scan.exclusions.iter().any(|e| e.why == Why::Unreadable));
}

#[test]
fn the_report_names_method_and_versions_and_spells_out_what_it_cannot_see() {
    let (_g, root) = seeded_hall();
    write(&root.join("HALL.md"), POLICY);
    let (_h, home) = hall_root();
    let ctx = Ctx::new(root);

    let report = inspect(
        &ctx,
        &InspectInput {
            home: Some(home),
            ..InspectInput::default()
        },
    )
    .unwrap()
    .value;

    assert_eq!(report.schema, "ivar.context.inspect/1");
    assert_eq!(report.totals.tokens.method, "estimate");
    assert!(report.totals.tokens.factors_version >= 1);
    assert_eq!(report.unattributed, "unknown");
    let not_covered: Vec<_> = report.not_covered.iter().map(|n| n.name).collect();
    assert!(not_covered.contains(&"native tools"));
    assert!(not_covered.contains(&"harness system prompt"));
    assert!(report.by_class.iter().any(|c| c.class == "policy"));
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(json["schema"], "ivar.context.inspect/1");
    let capabilities = &json["capabilities"][0];
    assert_eq!(capabilities["harness"], "claude-code");
    assert_eq!(
        capabilities["features"]["static_inventory"]["state"],
        "verified"
    );
    assert_eq!(
        capabilities["features"]["deferred_schemas"]["state"],
        "unknown"
    );
    assert!(json["sources"].as_array().is_some_and(|s| !s.is_empty()));
}

#[test]
fn detailed_inspect_projects_skill_selection_without_leaking_paths() {
    let (_guard, root) = seeded_hall();
    let (_home_guard, home) = hall_root();
    write(
        &root.join(".ivar/skills/release/SKILL.md"),
        "---\nname: write-release-notes\ndescription: Write release notes. Skip deployment requests.\n---\nBody\n",
    );
    let report = inspect(
        &Ctx::new(root.clone()),
        &InspectInput {
            detail: true,
            home: Some(home),
            ..InspectInput::default()
        },
    )
    .unwrap()
    .value;
    let row = report.selection.first().unwrap();
    assert_eq!(row.name.as_deref(), Some("write-release-notes"));
    assert_eq!(row.exposure, "unknown");
    assert!(
        row.description
            .as_deref()
            .is_some_and(|d| d.contains("Skip deployment"))
    );
    assert_eq!(row.version, None);
    assert_eq!(row.configuration, None);
    assert!(!row.location.starts_with(root.as_str()));
    let json = serde_json::to_value(report).unwrap();
    assert_eq!(
        json["selection"][0]["descriptions_visible"],
        serde_json::Value::Null
    );
    assert_eq!(json["selection"][0]["implicit"], serde_json::Value::Null);
}

#[test]
fn the_human_view_is_plain_text_once_colour_is_stripped() {
    let (_g, root) = seeded_hall();
    write(&root.join("HALL.md"), POLICY);
    let (_h, home) = hall_root();
    let ctx = Ctx::new(root);
    let report = inspect(
        &ctx,
        &InspectInput {
            detail: true,
            home: Some(home),
            ..InspectInput::default()
        },
    )
    .unwrap()
    .value;

    let mut out = Vec::new();
    report.write_human(&mut out).unwrap();
    // Colour is decided per stream by the app; stripped, the text is plain.
    let text = anstream::adapter::strip_str(&String::from_utf8(out).unwrap()).to_string();

    assert!(!text.contains('\u{1b}'));
    assert!(text.contains("Not covered:"));
    assert!(text.contains("Unattributed: unknown"));
}

#[test]
fn an_unknown_class_is_refused() {
    let (_g, root) = seeded_hall();
    let ctx = Ctx::new(root);

    let err = inspect(
        &ctx,
        &InspectInput {
            class: Some("nonsense".to_owned()),
            ..InspectInput::default()
        },
    )
    .unwrap_err();

    assert_eq!(err.code, "context.unknown_class");
}

#[test]
fn a_cwd_inside_a_repo_worktree_resolves_a_repo_target() {
    let (_g, root) = seeded_hall();
    let cwd = root.join(".ivar/repos/api/main");
    std::fs::create_dir_all(&cwd).unwrap();
    let ctx = Ctx::new(cwd);
    // The hall is found by walking up from the worktree.
    let report = inspect(&ctx, &InspectInput::default()).unwrap().value;

    assert_eq!(report.target.kind, "repo");
    assert_eq!(report.target.name.as_deref(), Some("api"));
}

#[test]
fn estimation_never_touches_the_network_or_a_cache_directory() {
    // The tokenizer is compiled in; this walks a hall with no home at all.
    let (_g, root) = seeded_hall();
    let ctx = Ctx::new(root);
    let report = inspect(
        &ctx,
        &InspectInput {
            home: Some(Utf8PathBuf::from("/nonexistent-home")),
            ..InspectInput::default()
        },
    );

    assert!(report.is_ok());
}

#[test]
fn only_the_plugins_the_harness_loads_are_counted() {
    let (_g, root) = hall_root();
    let (_h, home) = hall_root();
    install_plugin(&home, "off@m", "disabled", false);
    let skill = "---\nname: s\n---\nBody\n";
    write(
        &home.join(".claude/plugins/marketplaces/m/plugins/x/skills/offered/SKILL.md"),
        skill,
    );
    let bucket = home.join(".claude/plugins/synced/acct");
    write(
        &bucket.join("manifest.json"),
        r#"{"plugins":[{"name":"design","generation":2}]}"#,
    );
    write(&bucket.join("design/skills/stale/SKILL.md"), skill);
    write(&bucket.join("design~g2/skills/current/SKILL.md"), skill);
    write(&home.join(".claude/plugins/synced/.bucket-acct"), "");

    let scan = scan::walk(&Layout::at(root), &[], Some(&home));
    assert!(scan.exclusions.is_empty(), "{:?}", scan.exclusions);
    let found = origins(&scan).join("\n");

    assert!(found.contains("current"), "{found}");
    for absent in ["disabled", "offered", "stale"] {
        assert!(!found.contains(absent), "{absent}: {found}");
    }
}

#[test]
fn a_repo_skill_shipped_to_two_providers_counts_once() {
    let (_g, root) = hall_root();
    let worktree = root.join(".ivar/repos/api/main");
    let skill = "---\nname: s\n---\nBody\n";
    write(&worktree.join(".agents/skills/s/SKILL.md"), skill);
    write(&worktree.join(".claude/skills/s/SKILL.md"), skill);

    let scan = scan::walk(&Layout::at(root), &[("api".to_owned(), worktree)], None);

    assert_eq!(
        origins(&scan),
        [
            "api/.agents/skills/s/SKILL.md",
            "api/.claude/skills/s/SKILL.md"
        ]
    );
    assert!(scan.items[0].source.derived_from.is_none());
    assert_eq!(
        scan.items[1].source.derived_from.as_ref(),
        Some(&scan.items[0].source.id)
    );
}

#[cfg(unix)]
#[test]
fn a_parent_instruction_file_is_read_in_place_and_within_the_limit() {
    let (_g, outer) = hall_root();
    let (_o, elsewhere) = hall_root();
    write(&elsewhere.join("secret.md"), "TOP-SECRET-OUTSIDE\n");
    std::os::unix::fs::symlink(elsewhere.join("secret.md"), outer.join("AGENTS.md")).unwrap();
    write(
        &outer.join("CLAUDE.md"),
        &"x".repeat(usize::try_from(MAX_FILE_BYTES).unwrap() + 1),
    );
    let hall = outer.join("hall");
    std::fs::create_dir_all(&hall).unwrap();

    let scan = scan::walk(&Layout::at(hall), &[], None);

    assert!(scan.items.is_empty());
    assert!(scan.exclusions.iter().any(|e| e.why == Why::OutsideRoots));
    assert!(scan.exclusions.iter().any(|e| e.why == Why::TooLarge));
}

#[test]
fn the_memory_brief_is_a_memory_source() {
    let (_g, root) = seeded_hall();
    write(
        &root.join("docs/memory/preference/tone.md"),
        "---\ntitle: Tone\nkind: preference\n---\nBe brief.\n",
    );
    let ctx = Ctx::new(root);

    let report = inspect(
        &ctx,
        &InspectInput {
            hall_only: true,
            ..InspectInput::default()
        },
    )
    .unwrap()
    .value;

    assert!(
        report
            .sources
            .iter()
            .any(|s| s.class == "memory" && s.origin == "memory brief"),
        "{:?}",
        report.sources
    );
}

/// Text that estimates at about `tokens` tokens.
fn weighing(tokens: u64) -> String {
    let mut text = String::new();
    loop {
        let estimate = crate::infra::tokenize::estimate("claude", &text);
        let have = u64::midpoint(estimate.min, estimate.max);
        if have >= tokens {
            return text;
        }
        for _ in 0..((tokens - have) / 12).max(1) {
            text.push_str("Run the tests before you hand the work over. ");
        }
        text.push('\n');
    }
}

/// The shares of a measured first request of 28.7k tokens. The harness's own
/// tools (35%) and base instructions (16%) are in no file.
#[test]
fn a_hall_shaped_like_a_real_one_reproduces_the_class_layout() {
    const REQUEST: u64 = 28_700;
    let share = |percent: u64| REQUEST * percent / 100;
    let (_g, root) = seeded_hall();
    let (_h, home) = hall_root();
    write(&root.join("HALL.md"), &weighing(share(14)));
    // What the `---` lines and the key add to each catalog entry.
    let entry = |text: &str| format!("---\ndescription: {text}\n---\n");
    let wrapper = crate::infra::tokenize::estimate("claude", &entry(""));
    let overhead = u64::midpoint(wrapper.min, wrapper.max);
    let skill = entry(&weighing(share(26) / 75 - overhead)) + "Body\n";
    install_plugin(&home, "p@m", "plugin-0", true);
    for n in 0..25 {
        write(&root.join(format!(".ivar/skills/h{n}/SKILL.md")), &skill);
        write(&home.join(format!(".claude/skills/u{n}/SKILL.md")), &skill);
        write(
            &home.join(format!(
                ".claude/plugins/cache/plugin-0/skills/p{n}/SKILL.md"
            )),
            &skill,
        );
    }
    std::fs::remove_dir_all(home.join(".claude/plugins/cache/plugin-0/skills/plugin-0")).unwrap();
    write(&root.join(".claude/settings.json"), &weighing(share(9)));
    let ctx = Ctx::new(root);

    let report = inspect(
        &ctx,
        &InspectInput {
            home: Some(home),
            ..InspectInput::default()
        },
    )
    .unwrap()
    .value;

    let weight = |keep: &dyn Fn(&str, &str) -> bool| -> u64 {
        report
            .sources
            .iter()
            .filter(|s| s.counted && keep(s.class, s.part))
            .filter_map(|s| s.tokens.as_ref())
            .map(|t| u64::midpoint(t.min, t.max))
            .sum()
    };
    let percent = |tokens: u64| (tokens * 100 + REQUEST / 2) / REQUEST;
    assert_eq!(percent(weight(&|_, part| part == "catalog")), 26);
    assert_eq!(percent(weight(&|class, _| class == "policy")), 14);
    assert_eq!(percent(weight(&|class, _| class == "injected")), 9);
    let external = report.by_class.iter().find(|c| c.class == "external");
    assert_eq!(external.unwrap().sources, 50);
    assert_eq!(report.not_covered.len(), 2);
}

#[test]
fn a_user_skill_installed_for_two_providers_counts_once() {
    let (_g, root) = hall_root();
    let (_h, home) = hall_root();
    let skill = "---\nname: s\n---\nBody\n";
    write(&home.join(".claude/skills/s/SKILL.md"), skill);
    write(&home.join(".agents/skills/s/SKILL.md"), skill);

    let scan = scan::walk(&Layout::at(root), &[], Some(&home));

    let copies = scan
        .items
        .iter()
        .filter(|i| i.source.derived_from.is_some())
        .count();
    assert_eq!((scan.items.len(), copies), (2, 1));
}
