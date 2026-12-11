#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! Plan projection, the MCP allowlist and the instructions materialised from HALL.md.

use super::*;

// -- plan projection and bootstrap instructions ----------------------------

/// A feature session does not project `plans/` or `work` into the view dir.
#[test]
fn a_feature_session_does_not_project_plans_or_work() {
    let (_guard, root) = hall_with_promoted_feature();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    plan_create::create(
        &ctx,
        PlanCreateInput {
            feature: "checkout".to_owned(),
            artifacts: Vec::new(),
        },
    )
    .unwrap();

    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let view_dir = layout.feature_session(
        &FeatureName::new("checkout").unwrap(),
        &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
    );
    crate::action::session::view::materialise(
        &layout,
        &manifest_of(&root),
        Some(&feature),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    // The view dir must NOT contain a projected plans/ directory or a work symlink.
    assert_eq!(
        fs::read_symlink(&view_dir.join("plans")).unwrap(),
        fs::SymlinkTarget::Absent,
        "a feature session must not project plans/ into the view dir"
    );
    assert!(
        !fs::is_dir(&view_dir.join("plans")).unwrap(),
        "plans/ must not exist in the view dir"
    );
    assert_eq!(
        fs::read_symlink(&view_dir.join("work")).unwrap(),
        fs::SymlinkTarget::Absent,
        "a feature session must not project work into the view dir"
    );
    unguard_worktrees(&root);
}

/// A discovery session (no feature bound) gets no `plans/` projection at all.
#[test]
fn a_discovery_session_projects_no_plans() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let view_dir = layout.discovery_session(
        &crate::domain::name::SessionId::new("2c6e6f1e-2d8a-4b3a-9c2a-6a7f6f9a1b2c".to_owned())
            .unwrap(),
    );

    crate::action::session::view::materialise(
        &layout,
        &manifest_of(&root),
        None,
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    assert_eq!(
        fs::read_symlink(&view_dir.join("plans")).unwrap(),
        fs::SymlinkTarget::Absent,
        "a discovery session must not project any plan"
    );
    unguard_worktrees(&root);
}

/// The feature session's instruction file carries the hall's standing
/// instructions plus the session bootstrap block — without ever modifying the
/// hall's own file.
#[test]
fn a_feature_session_instruction_file_combines_hall_and_bootstrap() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());

    // `sync` wrote the hall's managed block into CLAUDE.md.
    let hall_file = layout.instruction_alias(&Provider::ClaudeCode);
    let hall_before = fs::read_text(&hall_file).unwrap().unwrap();
    assert!(
        hall_before.contains("managed:start"),
        "precondition: the hall instruction file carries the managed block"
    );

    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let view_dir = layout.feature_session(
        &FeatureName::new("checkout").unwrap(),
        &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
    );
    crate::action::session::view::materialise(
        &layout,
        &manifest_of(&root),
        Some(&feature),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    let view_instructions = fs::read_text(&view_dir.join("CLAUDE.md")).unwrap().unwrap();
    assert!(
        view_instructions.contains("ivar session — feature `checkout`"),
        "the view instruction file must carry the session bootstrap block: {view_instructions}"
    );
    assert!(
        view_instructions.contains("ivar plan status ../../plan.md"),
        "the bootstrap block must say how to re-derive the SPDD stage: {view_instructions}"
    );
    assert!(
        !view_instructions.contains("managed:start"),
        "a hall with no policy block is all policy: the root file delivers it, the view adds nothing"
    );

    // The hall's own file is untouched.
    assert_eq!(
        fs::read_text(&hall_file).unwrap().unwrap(),
        hall_before,
        "the hall's instruction file must never be modified by materialisation"
    );

    // A discovery session of a hall with no policy block gets no instruction
    // file: the root file already holds all of HALL.md.
    let discovery = layout.discovery_session(
        &crate::domain::name::SessionId::new("3d7f7f2e-3e9b-4c4a-8d3b-7b8f8f0a2c3d".to_owned())
            .unwrap(),
    );
    crate::action::session::view::materialise(
        &layout,
        &manifest_of(&root),
        None,
        Provider::ClaudeCode,
        &discovery,
    )
    .unwrap();
    assert_eq!(
        fs::read_text(&discovery.join("CLAUDE.md")).unwrap(),
        None,
        "a policy-less hall adds nothing in the view of a discovery session"
    );
    unguard_worktrees(&root);
}

// -- MCP allowlist derivation from manifest ---------------------------------

/// Two manifest MCP servers declared in reverse alphabetical order produce
/// a sorted, qualified allowlist.
#[test]
fn mcp_allowlist_sorts_servers_from_manifest() {
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![],
    )
    .unwrap()
    .with_mcp_servers(vec![
        crate::domain::mcp::McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp"),
        crate::domain::mcp::McpServerDef::new("github", "local").command("github-mcp"),
    ])
    .unwrap();

    let allowlist = mcp_allowlist(&manifest, &HallName::new("acme").unwrap());
    assert_eq!(allowlist, vec!["acme-figma", "acme-github"]);
}

/// A manifest with no MCP servers produces an empty allowlist, not an
/// omitted `--settings` flag — the list is always explicit.
#[test]
fn mcp_allowlist_is_empty_when_manifest_has_no_mcp_servers() {
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![],
    )
    .unwrap();

    let allowlist = mcp_allowlist(&manifest, &HallName::new("acme").unwrap());
    assert!(allowlist.is_empty());
}

/// The allowlist derives ONLY from `Manifest::mcp_servers()`. A manual
/// entry in `.mcp.json` (simulated here by constructing the manifest
/// without it) must not appear.
#[test]
fn mcp_allowlist_ignores_manual_mcp_json_entries() {
    // Simulate a manifest with only one server; a hand-edited `.mcp.json`
    // might hold a second. The allowlist must come from the manifest alone.
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![],
    )
    .unwrap()
    .with_mcp_servers(vec![
        crate::domain::mcp::McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp"),
    ])
    .unwrap();

    let allowlist = mcp_allowlist(&manifest, &HallName::new("acme").unwrap());
    assert_eq!(allowlist, vec!["acme-figma"]);
    // "acme-manual" (from a hypothetical .mcp.json extra key) must not appear.
    assert!(!allowlist.iter().any(|name| name.contains("manual")));
}

/// The allowlist serialised into `--settings` is valid JSON with the exact
/// shape Claude expects.
#[test]
fn mcp_settings_json_shape_matches_claude_expectations() {
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![],
    )
    .unwrap()
    .with_mcp_servers(vec![
        crate::domain::mcp::McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp"),
    ])
    .unwrap();

    let allowlist = mcp_allowlist(&manifest, &HallName::new("acme").unwrap());
    let settings = serde_json::json!({ "enabledMcpjsonServers": &allowlist });
    let serialised = serde_json::to_string(&settings).unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&serialised).unwrap();
    assert_eq!(
        parsed["enabledMcpjsonServers"],
        serde_json::json!(["acme-figma"])
    );
}

// -- instruction materialisation from HALL.md -----------------------------

/// A `HALL.md` with one policy block and one loose instruction.
const POLICY_HALL: &str = "# Hall\n\n<!-- ivar:policy:start -->\nNever force-push.\n<!-- ivar:policy:end -->\n\nPrefer small commits.\n";

#[test]
fn discovery_sessions_get_the_hall_minus_its_policy_for_both_providers() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = manifest_of(&root);
    fs::write_text(&root.join("HALL.md"), POLICY_HALL).unwrap();

    for provider in Provider::ALL {
        let view_dir = layout.discovery_session(
            &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
        );
        crate::action::session::view::materialise(&layout, &manifest, None, provider, &view_dir)
            .unwrap();
        let view = fs::read_text(&view_dir.join(provider.instruction_file()))
            .unwrap()
            .unwrap();
        assert!(view.contains("Prefer small commits."), "{provider}: {view}");
        assert!(
            !view.contains("Never force-push.") && !view.contains("ivar:policy"),
            "{provider}: policy is delivered once, from the root: {view}"
        );
    }
    unguard_worktrees(&root);
}

#[test]
fn a_policy_less_hall_adds_nothing_to_a_discovery_view() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = manifest_of(&root);
    for provider in Provider::ALL {
        let view_dir = layout.discovery_session(
            &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
        );
        crate::action::session::view::materialise(&layout, &manifest, None, provider, &view_dir)
            .unwrap();
        assert_eq!(
            fs::read_text(&view_dir.join(provider.instruction_file())).unwrap(),
            None,
            "{provider}"
        );
    }
    unguard_worktrees(&root);
}

#[test]
fn feature_sessions_prepend_the_bootstrap_then_the_non_policy_content() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = manifest_of(&root);
    fs::write_text(&root.join("HALL.md"), POLICY_HALL).unwrap();
    let feature = checkout_feature(&layout);
    let view_dir = layout.feature_session(
        &feature.name,
        &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
    );

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    let bootstrap =
        crate::harness::config::session::build_session_block(&feature.name, "../../plan.md");
    let view = fs::read_text(&view_dir.join("CLAUDE.md")).unwrap().unwrap();
    assert!(
        view.starts_with(&format!("{bootstrap}\n\n# Hall")),
        "{view}"
    );
    assert!(view.contains("Prefer small commits."), "{view}");
    assert!(!view.contains("Never force-push."), "{view}");
    unguard_worktrees(&root);
}

#[test]
fn the_root_alias_is_irrelevant_to_session_materialisation() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = manifest_of(&root);
    fs::write_text(&root.join("HALL.md"), POLICY_HALL).unwrap();
    // Break the alias so any read through it would differ from HALL.md.
    fs::remove_file(&root.join("CLAUDE.md")).unwrap();
    fs::write_text(&root.join("CLAUDE.md"), "alias bytes that must not leak\n").unwrap();
    let view_dir = layout.discovery_session(
        &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
    );

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        None,
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    let view = fs::read_text(&view_dir.join("CLAUDE.md")).unwrap().unwrap();
    assert!(view.contains("Prefer small commits."), "{view}");
    assert!(!view.contains("alias bytes"), "{view}");
    unguard_worktrees(&root);
}

#[test]
fn rematerialisation_repairs_a_modified_session_instruction_file() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = manifest_of(&root);
    fs::write_text(&root.join("HALL.md"), POLICY_HALL).unwrap();
    let feature = checkout_feature(&layout);
    let view_dir = layout.feature_session(
        &feature.name,
        &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
    );
    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();
    fs::write_text(&view_dir.join("CLAUDE.md"), "tampered\n").unwrap();

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    let restored = fs::read_text(&view_dir.join("CLAUDE.md")).unwrap().unwrap();
    assert!(
        restored.contains("ivar session — feature `checkout`"),
        "the bootstrap must be restored: {restored}"
    );
    assert!(
        restored.contains("Prefer small commits."),
        "the canonical content must be restored: {restored}"
    );
    unguard_worktrees(&root);
}

#[test]
fn an_unchanged_session_instruction_file_is_not_rewritten() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = manifest_of(&root);
    let feature = checkout_feature(&layout);
    let view_dir = layout.feature_session(
        &feature.name,
        &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
    );
    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();
    let before = fs::read_bytes(&view_dir.join("CLAUDE.md"))
        .unwrap()
        .unwrap();
    let before_mtime = std::fs::metadata(view_dir.join("CLAUDE.md").as_std_path())
        .ok()
        .and_then(|metadata| metadata.modified().ok());

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    assert_eq!(
        fs::read_bytes(&view_dir.join("CLAUDE.md"))
            .unwrap()
            .unwrap(),
        before
    );
    let mtime = std::fs::metadata(view_dir.join("CLAUDE.md").as_std_path())
        .ok()
        .and_then(|metadata| metadata.modified().ok());
    assert_eq!(
        mtime, before_mtime,
        "an unchanged file must not be rewritten"
    );
    unguard_worktrees(&root);
}

#[test]
fn missing_canonical_content_warns_but_lets_the_session_open() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = manifest_of(&root);
    let feature = checkout_feature(&layout);
    fs::remove_file(&root.join("HALL.md")).unwrap();

    // Discovery: no shared content, one warning.
    let discovery = layout.discovery_session(
        &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
    );
    let report = crate::action::session::view::materialise(
        &layout,
        &manifest,
        None,
        Provider::ClaudeCode,
        &discovery,
    )
    .unwrap();
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(
        report.warnings.first().unwrap().code,
        "instructions.canonical_unavailable"
    );
    assert_eq!(
        fs::read_text(&discovery.join("CLAUDE.md")).unwrap(),
        None,
        "a discovery session with no canonical content writes nothing"
    );

    // Feature: bootstrap only, the same warning.
    let feature_view = layout.feature_session(
        &feature.name,
        &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
    );
    let report = crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &feature_view,
    )
    .unwrap();
    assert_eq!(report.warnings.len(), 1);
    assert_eq!(
        report.warnings.first().unwrap().code,
        "instructions.canonical_unavailable"
    );
    let content = fs::read_text(&feature_view.join("CLAUDE.md"))
        .unwrap()
        .unwrap();
    assert!(
        content.contains("ivar session — feature `checkout`"),
        "the bootstrap must still land: {content}"
    );
    assert!(
        !content.contains("managed:start"),
        "without HALL.md there is no canonical content: {content}"
    );
    unguard_worktrees(&root);
}
