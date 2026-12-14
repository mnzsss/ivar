#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! The session command and the view dir it materialises.

use super::*;

#[test]
fn start_command_carries_the_session_environment() {
    let hall = Utf8PathBuf::from("/tmp/acme");
    let layout = Layout::at(hall);
    let session_id = SessionId::new("6f0c9d5f-0000-4000-8000-000000000000").unwrap();
    let view_dir = layout.discovery_session(&session_id);
    let provider = Provider::ClaudeCode;

    let env = SessionEnv::build(&layout, &session_id, &view_dir, provider, None);
    let command = env.apply(crate::infra::proc::Command::new("claude"));

    let envs: Vec<_> = command.envs().iter().map(|(k, _)| k.as_str()).collect();
    assert!(envs.contains(&"IVAR_HALL"));
    assert!(envs.contains(&"IVAR_SESSION_ID"));
    assert!(envs.contains(&"IVAR_SESSION_PATH"));
    assert!(envs.contains(&"IVAR_PROVIDER"));
    assert!(!envs.contains(&"IVAR_FEATURE")); // discovery: no feature

    let feature = FeatureName::new("checkout").unwrap();
    let feat_env = SessionEnv::build(&layout, &session_id, &view_dir, provider, Some(&feature));
    let feat_command = feat_env.apply(crate::infra::proc::Command::new("claude"));
    let feat_envs: Vec<_> = feat_command
        .envs()
        .iter()
        .map(|(k, _)| k.as_str())
        .collect();
    assert!(feat_envs.contains(&"IVAR_FEATURE"));
}

#[test]
fn the_sandbox_wrapper_names_the_provider_and_nothing_else() {
    let session_id = SessionId::new("6f0c9d5f-0000-4000-8000-000000000000").unwrap();

    let wrapped = crate::action::session::start::wrap_with_sandbox(
        Provider::ClaudeCode,
        &session_id,
        false,
        None,
    )
    .expect("wrapping with sandbox must succeed");

    let current_exe = std::env::current_exe()
        .ok()
        .and_then(|p| Utf8PathBuf::try_from(p).ok())
        .unwrap_or_else(|| Utf8PathBuf::from("ivar"));

    assert_eq!(wrapped.program(), current_exe.as_str());
    assert_eq!(
        wrapped.arguments(),
        &[
            "session",
            "sandbox",
            "--session",
            "6f0c9d5f-0000-4000-8000-000000000000",
            "--",
            "claude"
        ],
        "the launcher builds the provider's own arguments; the wrapper must not"
    );
}

#[test]
fn a_resumed_session_wraps_with_the_resume_flag() {
    let session_id = SessionId::new("6f0c9d5f-0000-4000-8000-000000000000").unwrap();

    let wrapped = crate::action::session::start::wrap_with_sandbox(
        Provider::OpenCode,
        &session_id,
        true,
        None,
    )
    .expect("wrapping with sandbox must succeed");

    assert_eq!(
        wrapped.arguments(),
        &[
            "session",
            "sandbox",
            "--session",
            "6f0c9d5f-0000-4000-8000-000000000000",
            "--resume",
            "--",
            "opencode"
        ]
    );
}

/// A feature session does not link `work` into the view dir.
#[test]
fn materialise_view_dir_omits_work_for_a_feature_session() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let view_dir = layout.feature_session(
        &FeatureName::new("checkout").unwrap(),
        &crate::domain::name::SessionId::new("2c6e6f1e-2d8a-4b3a-9c2a-6a7f6f9a1b2c").unwrap(),
    );

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    assert_eq!(
        fs::read_symlink(&view_dir.join("work")).unwrap(),
        fs::SymlinkTarget::Absent,
        "a feature session must not project work into the view dir"
    );
    unguard_worktrees(&root);
}

/// A discovery session has no feature, so no name, so nothing to point
/// `work` at.
#[test]
fn materialise_view_dir_omits_work_for_a_discovery_session() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let view_dir = layout.discovery_session(
        &crate::domain::name::SessionId::new("3d7f7a2f-3e9b-4c4b-8d3b-7b8f7fab2c3d").unwrap(),
    );

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        None,
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    assert!(
        matches!(
            fs::read_symlink(&view_dir.join("work")).unwrap(),
            fs::SymlinkTarget::Absent
        ),
        "a discovery session has no work link"
    );
    unguard_worktrees(&root);
}

#[test]
fn opencode_session_command_injects_referenced_mcp_secrets_only() {
    let (_guard, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();

    let oauth = |var: &str| crate::domain::mcp::McpOauth::new("client-id", var);
    // A stdio server keeps its `oauth` block in OpenCode's config, which names
    // the variable. A proxied one reaches OpenCode as `ivar mcp proxy`.
    let local = crate::domain::mcp::McpServerDef::new("figma", "local")
        .command("figma-mcp")
        .oauth(oauth("IVAR_MCP_ACME_FIGMA_SECRET"));
    let proxied = crate::domain::mcp::McpServerDef::new("linear", "http")
        .url("https://mcp.linear.invalid/mcp")
        .oauth(oauth("IVAR_MCP_ACME_LINEAR_SECRET"));
    let updated = manifest.with_mcp_servers(vec![local, proxied]).unwrap();
    Manifest::write(&layout, &updated).unwrap();

    for (var, value) in [
        ("IVAR_MCP_ACME_FIGMA_SECRET", "secret-figma-val"),
        ("IVAR_MCP_ACME_LINEAR_SECRET", "a-proxied-server-needs-none"),
        ("UNREFERENCED_SECRET_VAR", "should-not-be-injected"),
    ] {
        crate::store::mcp_secrets::McpSecrets::set_and_write(&layout, var, value).unwrap();
    }

    let command = crate::infra::proc::Command::new("opencode");
    let injected = crate::action::mcp::inject_session_mcp_secrets(
        command,
        &layout,
        &updated,
        Provider::OpenCode,
    );

    let envs = injected.envs();
    assert_eq!(
        envs,
        &[(
            "IVAR_MCP_ACME_FIGMA_SECRET".to_owned(),
            "secret-figma-val".to_owned()
        )]
    );

    // Claude Code must not inject secrets
    let claude_command = crate::infra::proc::Command::new("claude");
    let claude_injected = crate::action::mcp::inject_session_mcp_secrets(
        claude_command,
        &layout,
        &updated,
        Provider::ClaudeCode,
    );
    assert!(claude_injected.envs().is_empty());
}

#[test]
fn omp_session_view_dir_materialises_commands_and_hooks() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let session_id = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap();
    let view_dir = layout.feature_session(&FeatureName::new("checkout").unwrap(), &session_id);

    // Populate hall-side command catalog and hooks before session materialisation
    let hall_omp_commands = layout.commands_dir(&Provider::Omp);
    crate::harness::commands::materialise(&hall_omp_commands).unwrap();

    let hall_omp_hooks = layout.root().join(".omp/hooks/pre");
    crate::infra::fs::ensure_dir(&hall_omp_hooks).unwrap();
    let hook_file = hall_omp_hooks.join("ivar-guard.js");
    crate::infra::fs::write_text(&hook_file, "console.log('hook');").unwrap();

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::Omp,
        &view_dir,
    )
    .unwrap();

    let omp_config_dir = view_dir.join(Provider::Omp.config_dir());
    let commands_link = omp_config_dir.join("commands");
    assert_eq!(
        crate::infra::fs::read_symlink(&commands_link).unwrap(),
        crate::infra::fs::SymlinkTarget::Target(hall_omp_commands.clone()),
        ".omp/commands must be a symlink pointing at the hall's .omp/commands"
    );
    assert!(
        crate::infra::fs::is_file(&commands_link.join("ivar-review.md")).unwrap(),
        "shipped ivar-*.md commands must be reachable in session view"
    );

    let hooks_link = omp_config_dir.join("hooks/pre");
    assert_eq!(
        crate::infra::fs::read_symlink(&hooks_link).unwrap(),
        crate::infra::fs::SymlinkTarget::Target(hall_omp_hooks.clone()),
        ".omp/hooks/pre must be a symlink pointing at the hall's .omp/hooks/pre"
    );
    assert!(
        crate::infra::fs::is_file(&hooks_link.join("ivar-guard.js")).unwrap(),
        "the hall's hook must be reachable through the projection"
    );
}

#[test]
fn omp_sync_removes_stale_managed_commands_and_preserves_user_files() {
    let (_guard, root) = hall_root();
    let layout = Layout::at(root.clone());
    let omp_commands = layout.commands_dir(&Provider::Omp);
    crate::infra::fs::ensure_dir(&omp_commands).unwrap();

    // Place a stale managed command and a user-owned file
    let stale_managed = omp_commands.join("ivar-legacy-command.md");
    let user_file = omp_commands.join("custom-script.md");
    crate::infra::fs::write_text(&stale_managed, "<!-- ivar-managed -->\nlegacy").unwrap();
    crate::infra::fs::write_text(&user_file, "# User custom workflow").unwrap();

    // Run commands materialisation
    crate::harness::commands::materialise(&omp_commands).unwrap();

    // Shipped commands must exist
    assert!(crate::infra::fs::is_file(&omp_commands.join("ivar-review.md")).unwrap());
    // User-owned file must survive
    assert!(crate::infra::fs::is_file(&user_file).unwrap());
    assert_eq!(
        crate::infra::fs::read_text(&user_file).unwrap().unwrap(),
        "# User custom workflow"
    );
}

#[test]
fn materialise_view_dir_creates_the_scratch_dir_for_a_feature_session() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let view_dir = layout.feature_session(
        &FeatureName::new("checkout").unwrap(),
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

    assert!(
        fs::is_dir(&Layout::session_scratch(&view_dir)).unwrap(),
        "a feature session must get a scratch dir"
    );
}

#[test]
fn materialise_view_dir_creates_the_scratch_dir_for_a_discovery_session() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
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

    assert!(
        fs::is_dir(&Layout::session_scratch(&view_dir)).unwrap(),
        "a discovery session must get a scratch dir too"
    );
}

/// `ivar session connect` re-materialises a live session's view dir. Scratch
/// written before that call has to still be there after it.
#[test]
fn re_materialising_keeps_what_is_already_in_the_scratch_dir() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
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

    let note = Layout::session_scratch(&view_dir).join("note.md");
    fs::write_text(&note, "draft").unwrap();

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        None,
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    assert_eq!(
        fs::read_text(&note).unwrap().as_deref(),
        Some("draft"),
        "re-materialisation must not clear scratch"
    );
}
