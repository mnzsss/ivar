#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use clap::Parser as _;

use super::*;
use crate::cli::root::Cli;

fn command(args: &[&str]) -> Command {
    Cli::try_parse_from(std::iter::once("ivar").chain(args.iter().copied()))
        .unwrap_or_else(|e| panic!("{args:?}: {e}"))
        .command
}

#[test]
fn hook_mcp_credential_and_upgrade_verbs_are_machine_verbs() {
    for args in [
        &["guard", "--provider", "claude-code"][..],
        &["git-credential", "get"],
        &["upgrade"],
        &["session", "env"],
        &["graph", "mcp"],
    ] {
        assert!(is_machine_verb(&command(args)), "{args:?}");
    }
}

#[test]
fn context_inspect_skips_the_update_connection() {
    for args in [
        &["context", "inspect"][..],
        &["context", "inspect", "--live-mcp"],
    ] {
        assert!(notice_context(false, &command(args)).machine_verb);
    }
}

#[test]
fn ordinary_verbs_are_not_machine_verbs() {
    for args in [
        &["status"][..],
        &["doctor"],
        &["sync"],
        &["feature", "list"],
    ] {
        assert!(!is_machine_verb(&command(args)), "{args:?}");
    }
}

#[test]
fn json_marks_the_run_as_machine_output() {
    assert!(notice_context(true, &command(&["status"])).machine_output);
    assert!(!notice_context(false, &command(&["status"])).machine_output);
}

#[test]
fn a_test_build_is_never_a_release_build() {
    assert!(!notice_context(false, &command(&["status"])).release_build);
}

#[test]
fn the_mcp_proxy_is_a_hook_verb() {
    let proxy = command(&["mcp", "proxy", "linear"]);

    assert!(is_hook_verb(&proxy));
    assert!(notice_context(false, &proxy).machine_verb);
}

#[test]
fn chat_upgrade_never_dispatches_install_or_terminal_notice() {
    for args in [
        &["upgrade-notice", "check", "--json"][..],
        &["upgrade-notice", "later", "1.2.3"],
        &["upgrade-notice", "ignore", "1.2.3"],
    ] {
        let c = command(args);
        assert!(matches!(&c, Command::UpgradeNotice(_)));
        assert!(is_machine_verb(&c));
    }
    assert!(Cli::try_parse_from(["ivar", "upgrade-notice"]).is_err());
    assert!(Cli::try_parse_from(["ivar", "upgrade-notice", "install"]).is_err());
    assert!(!chat_enabled());
}
