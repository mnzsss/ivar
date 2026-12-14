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
