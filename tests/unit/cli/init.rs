#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::action::global::GlobalInitInput;
use crate::action::hall::InitInput;

#[test]
fn a_hall_gets_every_option_as_it_was_given() {
    let args = InitArgs {
        path: Utf8PathBuf::from("a/dir"),
        name: Some("acme".into()),
        provider: vec!["codex".into()],
        git: true,
        origin: Some("backup.git".into()),
        global: false,
    };
    let input: InitInput = args.into();
    assert_eq!(input.path, Utf8PathBuf::from("a/dir"));
    assert_eq!(input.name.as_deref(), Some("acme"));
    assert_eq!(input.provider.as_deref(), Some("codex"));
    assert!(input.git);
    assert_eq!(input.origin.as_deref(), Some("backup.git"));
}

#[test]
fn global_takes_several_agents_and_names_the_options_of_a_hall() {
    let args = InitArgs {
        path: Utf8PathBuf::from("other"),
        name: Some("acme".into()),
        provider: vec!["codex".into(), "opencode".into()],
        git: true,
        origin: None,
        global: true,
    };
    let input: GlobalInitInput = args.into();
    assert_eq!(input.providers, ["codex", "opencode"]);
    assert_eq!(
        input.hall_options,
        [("a directory", true), ("--name", true), ("--git", true)]
    );
}
