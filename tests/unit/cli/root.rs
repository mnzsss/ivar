#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use clap::CommandFactory as _;
use rstest::rstest;

use super::*;
use crate::action::upgrade::command::UpgradeInput;

#[test]
fn cli_definition_is_valid() {
    // `debug_assert` panics on a malformed clap definition (duplicate
    // ids, conflicting args, ...) — the cheapest test that the derive
    // actually produced a usable `Command`.
    Cli::command().debug_assert();
}

#[rstest]
#[case::git_credential_get(&["ivar", "git-credential", "get"], |command: &Command| matches!(command, Command::GitCredential(args) if args.operation.as_deref() == Some("get")))]
#[case::git_credential_store(&["ivar", "git-credential", "store"], |command: &Command| matches!(command, Command::GitCredential(args) if args.operation.as_deref() == Some("store")))]
#[case::git_credential_erase(&["ivar", "git-credential", "erase"], |command: &Command| matches!(command, Command::GitCredential(args) if args.operation.as_deref() == Some("erase")))]
// gitcredentials(7): the helper must ignore an operation it does not implement, so clap must not reject it first.
#[case::git_credential_unknown_operation(&["ivar", "git-credential", "capability"], |command: &Command| matches!(command, Command::GitCredential(args) if args.operation.as_deref() == Some("capability")))]
#[case::feature_create_base(&["ivar", "feature", "create", "checkout", "--base", "develop"], |command: &Command| matches!(command, Command::Feature(FeatureCommand::Create(args)) if args.base.as_deref() == Some("develop")))]
#[case::feature_create_parent_via_strategy(&["ivar", "feature", "create", "child", "--parent", "parent", "--via", "pr", "--strategy", "rebase"], |command: &Command| matches!(command, Command::Feature(FeatureCommand::Create(args)) if args.parent.as_deref() == Some("parent") && args.via.as_deref() == Some("pr") && args.strategy.as_deref() == Some("rebase")))]
#[case::feature_reparent_child_and_parent(&["ivar", "feature", "reparent", "child", "--parent", "new-parent"], |command: &Command| matches!(command, Command::Feature(FeatureCommand::Reparent(args)) if args.child.as_deref() == Some("child") && args.parent == "new-parent"))]
#[case::feature_status_recursive(&["ivar", "feature", "status", "parent", "--recursive"], |command: &Command| matches!(command, Command::Feature(FeatureCommand::Status(args)) if args.recursive))]
#[case::feature_integrate_via_strategy(&["ivar", "feature", "integrate", "child", "--via", "pr", "--strategy", "rebase"], |command: &Command| matches!(command, Command::Feature(FeatureCommand::Integrate(args)) if args.feature.as_deref() == Some("child") && args.via.as_deref() == Some("pr") && args.strategy.as_deref() == Some("rebase")))]
#[case::feature_rebase_onto(&["ivar", "feature", "rebase", "checkout", "--onto", "main"], |command: &Command| matches!(command, Command::Feature(FeatureCommand::Rebase(args)) if args.onto.as_deref() == Some("main")))]
#[case::feature_deliver_global_draft(&["ivar", "feature", "deliver", "checkout", "--draft"], |command: &Command| matches!(command, Command::Feature(FeatureCommand::Deliver(args)) if args.global_metadata.draft == Some(true)))]
#[case::session_sandbox_trailing_argv(&["ivar", "session", "sandbox", "--session", "6f0c9d5f-0000-4000-8000-000000000000", "--", "claude", "--resume"], |command: &Command| matches!(command, Command::Session(SessionCommand::Sandbox(args)) if args.session == "6f0c9d5f-0000-4000-8000-000000000000" && args.command == ["claude", "--resume"]))]
#[case::session_relay_without_feature(&["ivar", "session", "relay", "--provider", "claude-code"], |command: &Command| matches!(command, Command::Session(SessionCommand::Relay(args)) if args.feature.is_none() && args.provider == "claude-code"))]
#[case::session_relay_with_feature(&["ivar", "session", "relay", "feat-a", "--provider", "claude-code"], |command: &Command| matches!(command, Command::Session(SessionCommand::Relay(args)) if args.feature.as_deref() == Some("feat-a") && args.provider == "claude-code"))]
#[case::session_start_with_prompt(&["ivar", "session", "start", "checkout", "--prompt", "-review it"], |command: &Command| matches!(command, Command::Session(SessionCommand::Start(args)) if args.prompt.as_deref() == Some("-review it")))]
#[case::session_sandbox_with_prompt(&["ivar", "session", "sandbox", "--session", "6f0c9d5f-0000-4000-8000-000000000000", "--prompt=-go", "--", "claude"], |command: &Command| matches!(command, Command::Session(SessionCommand::Sandbox(args)) if args.prompt.as_deref() == Some("-go") && args.command == ["claude"]))]
#[case::session_list(&["ivar", "session", "list"], |command: &Command| matches!(command, Command::Session(SessionCommand::List)))]
#[case::review_comment_add(&["ivar", "review", "comment", "add", "checkout", "--repo", "api", "--file", "src/lib.rs", "--lines", "3-5", "--body", "- rename this"], |command: &Command| matches!(command, Command::Review(ReviewCommand::Comment(CommentCommand::Add(args))) if args.feature.as_deref() == Some("checkout") && args.lines == "3-5" && args.body == "- rename this"))]
#[case::review_comment_resolve_without_feature(&["ivar", "review", "comment", "resolve", "c1"], |command: &Command| matches!(command, Command::Review(ReviewCommand::Comment(CommentCommand::Resolve(args))) if args.feature.is_none() && args.id == "c1"))]
#[case::execute_finish_without_plan(&["ivar", "feature", "execute", "finish", "checkout", "--report-json", "r.json", "--outcome", "succeeded"], |command: &Command| matches!(command, Command::Feature(FeatureCommand::Execute(ExecuteCommand::Finish(args))) if args.plan.is_none()))]
#[case::execute_accept_revision_without_plan(&["ivar", "feature", "execute", "accept-revision", "checkout"], |command: &Command| matches!(command, Command::Feature(FeatureCommand::Execute(ExecuteCommand::AcceptRevision(args))) if args.plan.is_none()))]
#[case::execute_status_with_plan(&["ivar", "feature", "execute", "status", "checkout", "--plan", "custom/plan.md"], |command: &Command| matches!(command, Command::Feature(FeatureCommand::Execute(ExecuteCommand::Status(args))) if args.plan.as_deref() == Some("custom/plan.md")))]
#[case::mcp_status_flags(&["ivar", "mcp", "status", "figma", "--provider", "claude-code", "--live"], |command: &Command| matches!(command, Command::Mcp(McpCommand::Status(args)) if args.server.as_deref() == Some("figma") && args.provider.as_deref() == Some("claude-code") && args.live))]
#[case::mcp_status_defaults(&["ivar", "mcp", "status"], |command: &Command| matches!(command, Command::Mcp(McpCommand::Status(args)) if args.server.is_none() && args.provider.is_none() && !args.live))]
#[case::mcp_add_preset(&["ivar", "mcp", "add", "figma"], |command: &Command| matches!(command, Command::Mcp(McpCommand::Add(args)) if args.name == "figma" && args.url.is_none()))]
#[case::mcp_add_url(&["ivar", "mcp", "add", "sentry", "--url", "https://mcp.sentry.dev/mcp"], |command: &Command| matches!(command, Command::Mcp(McpCommand::Add(args)) if args.name == "sentry" && args.url.as_deref() == Some("https://mcp.sentry.dev/mcp")))]
#[case::mcp_add_stdio(&["ivar", "mcp", "add", "files", "--command", "npx", "--", "-y", "@mcp/fs"], |command: &Command| matches!(command, Command::Mcp(McpCommand::Add(args)) if args.command.as_deref() == Some("npx") && args.args == ["-y", "@mcp/fs"] && args.url.is_none()))]
#[case::mcp_edit_url(&["ivar", "mcp", "edit", "x", "--url", "https://x.test/mcp"], |command: &Command| matches!(command, Command::Mcp(McpCommand::Edit(args)) if args.name == "x" && args.url.as_deref() == Some("https://x.test/mcp") && args.command.is_none()))]
fn cli_parses_argv_into_command(#[case] argv: &[&str], #[case] expected: fn(&Command) -> bool) {
    let cli = Cli::try_parse_from(argv).unwrap_or_else(|error| panic!("{argv:?} refused: {error}"));

    assert!(
        expected(&cli.command),
        "{argv:?} parsed as {:?}",
        cli.command
    );
}

/// `--provider` picks one harness; `--all-providers` runs every harness the
/// hall lists. Naming both at once is not "pick one for me" — it is a
/// contradiction, so clap's `conflicts_with` refuses it outright rather than
/// letting `action::mcp::auth` guess which one wins.
#[test]
fn mcp_auth_rejects_provider_with_all_providers() {
    let error = Cli::try_parse_from([
        "ivar",
        "mcp",
        "auth",
        "figma",
        "--provider",
        "opencode",
        "--all-providers",
    ])
    .unwrap_err();

    assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
}

#[test]
fn color_mode_maps_to_the_override_colour_expects() {
    assert_eq!(ColorMode::Auto.as_override(), None);
    assert_eq!(ColorMode::Always.as_override(), Some(true));
    assert_eq!(ColorMode::Never.as_override(), Some(false));
}

#[test]
fn session_sandbox_subcommand_is_hidden_from_session_help() {
    use clap::CommandFactory;
    let mut app = Cli::command();
    let session_subcommand = app
        .find_subcommand_mut("session")
        .expect("session subcommand must exist");
    let mut help_bytes = Vec::new();
    session_subcommand.write_help(&mut help_bytes).unwrap();
    let help_str = String::from_utf8(help_bytes).unwrap();
    assert!(
        !help_str.contains("sandbox"),
        "hidden sandbox subcommand should not appear in session help:\n{help_str}"
    );
}

#[test]
fn repo_create_requires_exactly_one_mode_and_maps_public() {
    assert!(Cli::try_parse_from(["ivar", "repo", "create", "notes"]).is_err());
    assert!(
        Cli::try_parse_from(["ivar", "repo", "create", "notes", "--local", "--remote"]).is_err()
    );
    assert!(
        Cli::try_parse_from(["ivar", "repo", "create", "notes", "--local", "--public"]).is_err()
    );

    let cli =
        Cli::try_parse_from(["ivar", "repo", "create", "notes", "--remote", "--public"]).unwrap();
    let Command::Repo(RepoCommand::Create(args)) = cli.command else {
        panic!("expected repo create")
    };
    let input: repo_create::CreateInput = args.into();
    assert_eq!(input.mode, repo_create::CreateMode::Remote { public: true });
    assert_eq!(input.default_branch, None);

    let cli_local = Cli::try_parse_from(["ivar", "repo", "create", "notes", "--local"]).unwrap();
    let Command::Repo(RepoCommand::Create(args_local)) = cli_local.command else {
        panic!("expected repo create")
    };
    let input_local: repo_create::CreateInput = args_local.into();
    assert_eq!(input_local.mode, repo_create::CreateMode::Local);
    assert_eq!(input_local.default_branch, None);
}

#[test]
fn repo_view_defaults_to_every_declared_repo_and_accepts_a_subset() {
    let cli = Cli::try_parse_from(["ivar", "repo", "view"]).unwrap();
    let Command::Repo(RepoCommand::View(args)) = cli.command else {
        panic!("expected repo view")
    };
    let input: repo_view::ViewInput = args.into();
    assert!(
        input.repos.is_empty(),
        "naming no repo means every declared repo, not none"
    );

    let cli = Cli::try_parse_from(["ivar", "repo", "view", "api", "web"]).unwrap();
    let Command::Repo(RepoCommand::View(args)) = cli.command else {
        panic!("expected repo view")
    };
    let input: repo_view::ViewInput = args.into();
    assert_eq!(input.repos, vec!["api".to_owned(), "web".to_owned()]);
}

#[test]
fn upgrade_parses_with_and_without_check() {
    let cli = Cli::try_parse_from(["ivar", "upgrade"]).unwrap();
    match cli.command {
        Command::Upgrade(args) => assert!(!UpgradeInput::from(args).check),
        other => panic!("expected Upgrade, got {other:?}"),
    }

    let cli = Cli::try_parse_from(["ivar", "upgrade", "--check"]).unwrap();
    match cli.command {
        Command::Upgrade(args) => assert!(UpgradeInput::from(args).check),
        other => panic!("expected Upgrade, got {other:?}"),
    }
}

#[test]
fn guard_takes_a_hidden_slice_for_claude_code_only() {
    let cli = Cli::try_parse_from(["ivar", "guard", "--provider", "claude-code", "--slice", "2"])
        .unwrap();
    let Command::Guard(args) = cli.command else {
        panic!("expected the guard command");
    };
    let input = guard_cmd::GuardInput::try_from(args).unwrap();
    // `cli` may import only `action` (tests/static_checks/architecture.rs), so compare by Debug name.
    assert_eq!(format!("{:?}", input.provider), "ClaudeCode");
    assert_eq!(input.slice, Some(2));

    let cli = Cli::try_parse_from(["ivar", "guard", "--provider", "omp", "--slice", "1"]).unwrap();
    let Command::Guard(args) = cli.command else {
        panic!("expected the guard command");
    };
    assert!(guard_cmd::GuardInput::try_from(args).is_err());

    let cli = Cli::try_parse_from(["ivar", "guard", "--provider", "omp"]).unwrap();
    let Command::Guard(args) = cli.command else {
        panic!("expected the guard command");
    };
    assert_eq!(guard_cmd::GuardInput::try_from(args).unwrap().slice, None);

    let mut root = Cli::command();
    let help = root
        .find_subcommand_mut("guard")
        .unwrap()
        .render_long_help()
        .to_string();
    assert!(!help.contains("--slice"), "{help}");
}

#[test]
fn context_inspect_forwards_live_mcp_only_when_requested() {
    for live in [false, true] {
        let mut argv = vec!["ivar", "context", "inspect"];
        if live {
            argv.push("--live-mcp");
        }
        let cli = Cli::try_parse_from(argv).unwrap();
        let Command::Context(crate::cli::context::ContextCommand::Inspect(args)) = cli.command
        else {
            panic!("expected context inspect");
        };
        let input: crate::action::context::inspect::InspectInput = args.into();
        assert_eq!(input.live_mcp, live);
    }
}
