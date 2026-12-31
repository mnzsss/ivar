#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::process::Command as ProcessCommand;

use super::*;
use crate::action::Ctx;
use crate::domain::provider::Provider;
use crate::infra::proc::{Command, redirect_on_this_thread};
use crate::test_support::canonical_temp_dir;

fn context(home: &camino::Utf8Path) -> Ctx {
    Ctx::new(home.to_owned()).with_home(Some(home.to_owned()))
}

#[test]
fn it_works_without_a_repository_and_starts_with_claude_code() {
    let (_guard, home) = canonical_temp_dir();
    let _git = redirect_on_this_thread("git", Command::new("sh").args(["-c", "exit 128"]));
    let report = init(&context(&home), &GlobalInitInput::default()).unwrap();
    let root = home.join(".ivar/global");
    assert_eq!(report.value.root, root);
    assert_eq!(
        report.value.providers,
        BTreeSet::from([Provider::ClaudeCode])
    );
    assert!(root.join("settings/config.json").is_file());
    assert!(root.join("repo/skills").is_dir());
}

#[test]
fn the_agents_change_only_when_they_are_named() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = context(&home);
    init(&ctx, &GlobalInitInput::default()).unwrap();
    let skill = home.join(".ivar/global/repo/skills/notes");
    crate::infra::fs::ensure_dir(&skill).unwrap();
    crate::infra::fs::write_text(
        &skill.join("SKILL.md"),
        "---\nname: notes\ndescription: notes\n---\nbody\n",
    )
    .unwrap();
    init(
        &ctx,
        &GlobalInitInput {
            providers: vec!["codex".to_owned()],
            ..GlobalInitInput::default()
        },
    )
    .unwrap();
    let unchanged = init(&ctx, &GlobalInitInput::default()).unwrap();
    assert_eq!(unchanged.value.providers, BTreeSet::from([Provider::Codex]));
    assert!(!home.join(".claude/skills/notes").exists());
    assert!(home.join(".agents/skills/notes/SKILL.md").is_file());
}

#[test]
fn a_credential_in_the_address_is_refused_and_not_repeated() {
    let (_guard, home) = canonical_temp_dir();
    let error = init(
        &context(&home),
        &GlobalInitInput {
            origin: Some("https://me:s3cr3t@example.com/skills.git".to_owned()),
            ..GlobalInitInput::default()
        },
    )
    .unwrap_err();
    let text = format!("{error:?} {error}");
    assert!(text.contains("skill.global.origin_credential"));
    assert!(!text.contains("s3cr3t"));
    assert!(!home.join(".ivar").exists());
}

#[test]
fn a_repository_is_linked_once_and_never_replaced() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = context(&home);
    let input = GlobalInitInput {
        origin: Some("backup.git".to_owned()),
        ..GlobalInitInput::default()
    };
    init(&ctx, &input).unwrap();
    init(&ctx, &input).unwrap();
    let error = init(
        &ctx,
        &GlobalInitInput {
            providers: vec!["codex".to_owned()],
            origin: Some("other.git".to_owned()),
            ..GlobalInitInput::default()
        },
    )
    .unwrap_err();
    assert!(format!("{error:?}").contains("skill.global.origin_conflict"));
    let global = Global::read(&ctx).unwrap();
    assert_eq!(
        global.config.providers,
        BTreeSet::from([Provider::ClaudeCode])
    );
    assert_eq!(
        crate::git::linked::origin(&global.layout.repo()).unwrap(),
        Some(home.join("backup.git").to_string())
    );
}

#[test]
fn a_git_that_fails_changes_no_choice() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = context(&home);
    let _git = redirect_on_this_thread("git", Command::new("sh").args(["-c", "exit 128"]));
    let error = init(
        &ctx,
        &GlobalInitInput {
            providers: vec!["codex".to_owned()],
            origin: Some("backup.git".to_owned()),
            ..GlobalInitInput::default()
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("exit 128") || error.to_string().contains("exited 128"));
    let global = Global::read(&ctx).unwrap();
    assert_eq!(
        global.config.providers,
        BTreeSet::from([Provider::ClaudeCode])
    );
}

#[test]
fn what_it_cannot_use_is_refused_before_anything_is_created() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = context(&home);
    for input in [
        GlobalInitInput {
            providers: vec!["nobody".to_owned()],
            ..GlobalInitInput::default()
        },
        GlobalInitInput {
            hall_options: vec![("--name", true)],
            ..GlobalInitInput::default()
        },
        GlobalInitInput {
            origin: Some("  ".to_owned()),
            ..GlobalInitInput::default()
        },
        GlobalInitInput {
            origin: Some("-upload-pack=x".to_owned()),
            ..GlobalInitInput::default()
        },
    ] {
        assert!(init(&ctx, &input).is_err());
        assert!(!home.join(".ivar").exists());
    }
}

#[test]
fn a_path_is_taken_from_where_the_command_runs() {
    let (_guard, home) = canonical_temp_dir();
    let work = home.join("work");
    crate::infra::fs::ensure_dir(&work).unwrap();
    let ctx = Ctx::new(work.clone()).with_home(Some(home));
    let report = init(
        &ctx,
        &GlobalInitInput {
            origin: Some("../skills.git".to_owned()),
            ..GlobalInitInput::default()
        },
    )
    .unwrap();
    assert_eq!(
        report.value.origin.as_deref(),
        Some(work.join("../skills.git").as_str())
    );
}

#[test]
fn a_colon_after_the_first_slash_stays_a_path() {
    let (_guard, home) = canonical_temp_dir();
    let work = home.join("work");
    crate::infra::fs::ensure_dir(&work).unwrap();
    let ctx = Ctx::new(work.clone()).with_home(Some(home));
    let report = init(
        &ctx,
        &GlobalInitInput {
            origin: Some("./dir:1/skills.git".to_owned()),
            ..GlobalInitInput::default()
        },
    )
    .unwrap();
    assert_eq!(
        report.value.origin.as_deref(),
        Some(work.join("./dir:1/skills.git").as_str())
    );
}

#[test]
fn an_address_changed_with_git_gets_the_credential_helper() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = context(&home);
    init(
        &ctx,
        &GlobalInitInput {
            origin: Some("git@github.com:ana/skills.git".to_owned()),
            ..GlobalInitInput::default()
        },
    )
    .unwrap();
    let repo = home.join(".ivar/global/repo");
    let output = ProcessCommand::new("git")
        .args([
            "--git-dir",
            repo.join(".git").as_str(),
            "remote",
            "set-url",
            "origin",
            "https://github.com/ana/skills.git",
        ])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert!(output.status.success());
    init(
        &ctx,
        &GlobalInitInput {
            origin: Some("https://github.com/ana/skills.git".to_owned()),
            ..GlobalInitInput::default()
        },
    )
    .unwrap();
    let helper = ProcessCommand::new("git")
        .args([
            "--git-dir",
            repo.join(".git").as_str(),
            "config",
            "--local",
            "--get",
            "credential.helper",
        ])
        .current_dir(&repo)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&helper.stdout).trim(),
        "!ivar git-credential"
    );
}

#[test]
fn a_broken_linked_configuration_does_not_change_the_agents() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = context(&home);
    init(&ctx, &GlobalInitInput::default()).unwrap();
    let repo = home.join(".ivar/global/repo");
    crate::git::linked::link(&repo, "backup.git").unwrap();
    crate::infra::fs::write_text(&repo.join(".git/config"), "[broken\n").unwrap();
    let error = init(
        &ctx,
        &GlobalInitInput {
            providers: vec!["codex".to_owned()],
            ..GlobalInitInput::default()
        },
    )
    .unwrap_err();
    assert!(error.to_string().contains("config"));
    assert_eq!(
        Global::read(&ctx).unwrap().config.providers,
        BTreeSet::from([Provider::ClaudeCode])
    );
}

#[test]
fn every_credential_address_is_refused_without_repeating_its_secret() {
    for origin in [
        "https://me:s3cr3t@example.com/skills.git",
        " https://s3cr3t@example.com/skills.git ",
        "ssh://me:s3cr3t@example.com/skills.git",
    ] {
        let (_guard, home) = canonical_temp_dir();
        let error = init(
            &context(&home),
            &GlobalInitInput {
                origin: Some(origin.to_owned()),
                ..GlobalInitInput::default()
            },
        )
        .unwrap_err();
        assert!(format!("{error:?}").contains("skill.global.origin_credential"));
        assert!(!format!("{error:?} {error}").contains("s3cr3t"));
        assert!(!home.join(".ivar").exists());
    }
}

#[test]
fn the_text_says_what_to_do_next() {
    let (_guard, home) = canonical_temp_dir();
    let ctx = context(&home);
    let local = init(&ctx, &GlobalInitInput::default()).unwrap();
    let mut text = Vec::new();
    local.value.write_human(&mut text).unwrap();
    assert!(
        String::from_utf8(text)
            .unwrap()
            .contains("ivar init -g --origin <url>")
    );
    let linked = init(
        &ctx,
        &GlobalInitInput {
            origin: Some("backup.git".to_owned()),
            ..GlobalInitInput::default()
        },
    )
    .unwrap();
    let mut text = Vec::new();
    linked.value.write_human(&mut text).unwrap();
    assert!(
        String::from_utf8(text)
            .unwrap()
            .contains("ivar skill sync -g")
    );
}
