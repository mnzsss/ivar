#![allow(clippy::unwrap_used)]

use clap::Parser as _;

use crate::cli::root::{Cli, Command, McpCommand};

#[test]
fn mcp_proxy_takes_the_server_name() {
    let cli = Cli::try_parse_from(["ivar", "mcp", "proxy", "linear"]).unwrap();

    assert!(matches!(
        cli.command,
        Command::Mcp(McpCommand::Proxy(args)) if args.server == "linear"
    ));
}

#[test]
fn mcp_auth_reads_a_key_from_stdin_with_a_label() {
    let cli = Cli::try_parse_from([
        "ivar",
        "mcp",
        "auth",
        "linear",
        "--token-stdin",
        "--account-label",
        "work",
    ])
    .unwrap();

    assert!(matches!(
        cli.command,
        Command::Mcp(McpCommand::Auth(args))
            if args.token_stdin && args.account_label.as_deref() == Some("work")
    ));
}

#[rstest::rstest]
#[case(&["--provider", "codex"])]
#[case(&["--all-providers"])]
fn token_stdin_conflicts_with_the_provider_flags(#[case] flags: &[&str]) {
    let mut args = vec!["ivar", "mcp", "auth", "linear", "--token-stdin"];
    args.extend_from_slice(flags);

    let error = Cli::try_parse_from(args).unwrap_err();

    assert_eq!(error.kind(), clap::error::ErrorKind::ArgumentConflict);
}
