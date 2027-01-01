#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::os::unix::fs::symlink;

use super::*;
use crate::action::Ctx;
use crate::store::global as store;
use crate::test_support::canonical_temp_dir;

const CLAUDE: &str = ".claude/CLAUDE.md";
const CODEX: &str = ".codex/AGENTS.md";
const OMP: &str = ".omp/agent/AGENTS.md";

fn ctx(home: &Utf8Path) -> Ctx {
    Ctx::new(home.to_owned()).with_home(Some(home.to_owned()))
}

fn open(home: &Utf8Path, providers: &[Provider]) -> Global {
    let mut global = Global::write(&ctx(home)).unwrap();
    global.config.providers = BTreeSet::from_iter(providers.iter().copied());
    store::write_config(&global.layout, &global.config).unwrap();
    global
}

fn put(path: &Utf8Path, text: &str) {
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(path, text).unwrap();
}

fn hand_link(target: &Utf8Path, link: &Utf8Path) {
    fs::ensure_dir(link.parent().unwrap()).unwrap();
    symlink(target, link).unwrap();
}

fn target(path: &Utf8Path) -> Option<Utf8PathBuf> {
    match fs::read_symlink(path).unwrap() {
        fs::SymlinkTarget::Target(target) => Some(target),
        _ => None,
    }
}

fn gone(path: &Utf8Path) -> bool {
    path.symlink_metadata().is_err()
}

fn codes(issues: &[Issue]) -> Vec<&'static str> {
    issues.iter().map(|issue| issue.code).collect()
}

#[test]
fn every_chosen_agent_gets_the_link_and_no_other() {
    for provider in Provider::SELECTABLE {
        let (_guard, home) = canonical_temp_dir();
        let global = open(&home, &[provider]);
        let source = global.layout.instructions();
        put(&source, "rules\n");

        assert_eq!(global.link().unwrap(), [], "{provider}");

        for other in Provider::SELECTABLE {
            let file = other.user_instructions_file();
            let expected = (file == provider.user_instructions_file()).then(|| source.clone());
            let path = home.join(file);
            assert_eq!(target(&path), expected, "{provider}: {file}");
            assert_eq!(gone(&path), expected.is_none(), "{provider}: {file}");
        }
    }
}

#[test]
fn an_empty_file_is_linked_like_any_text() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode]);
    put(&global.layout.instructions(), "");

    assert_eq!(global.link().unwrap(), []);

    assert_eq!(
        target(&home.join(CLAUDE)),
        Some(global.layout.instructions())
    );
}

#[test]
fn without_the_file_nothing_is_done_or_said() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode, Provider::Codex]);
    put(&global.layout.repo().join("AGENTS.md"), "about this repo\n");
    put(&home.join(".codex"), "file");

    assert_eq!(global.link().unwrap(), []);
    assert!(gone(&home.join(CLAUDE)));

    // Nor when `instructions` is not a folder, or is an empty one.
    let folder = global.layout.repo().join("instructions");
    put(&folder, "file");
    assert_eq!(global.link().unwrap(), []);
    fs::remove_file(&folder).unwrap();
    fs::ensure_dir(&folder).unwrap();
    assert_eq!(global.link().unwrap(), []);
    assert!(gone(&home.join(CLAUDE)));

    // The silence is for want of the file: with it, the same home gets a link.
    put(&global.layout.instructions(), "rules\n");
    global.link().unwrap();
    assert!(target(&home.join(CLAUDE)).is_some());
}

#[test]
fn an_agent_left_out_and_a_deleted_file_lose_the_link() {
    let (_guard, home) = canonical_temp_dir();
    let mut global = open(&home, &[Provider::ClaudeCode, Provider::Codex]);
    put(&global.layout.instructions(), "rules\n");
    global.link().unwrap();

    global.config.providers = BTreeSet::from([Provider::ClaudeCode]);
    assert_eq!(global.link().unwrap(), []);
    assert!(gone(&home.join(CODEX)));
    assert!(target(&home.join(CLAUDE)).is_some());

    fs::remove_file(&global.layout.instructions()).unwrap();
    assert_eq!(global.link().unwrap(), []);
    assert!(gone(&home.join(CLAUDE)));
}

/// Before ivar linked anything, people linked their agents by hand to other
/// files of the repository. Removing such a link would leave the agent with no
/// instructions, so it is replaced but never removed.
#[test]
fn a_link_made_by_hand_into_the_repository_is_replaced_but_never_removed() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode]);
    let common = global.layout.repo().join("profile/common.md");
    put(&common, "common\n");
    hand_link(&common, &home.join(CLAUDE));
    hand_link(&common, &home.join(CODEX));

    assert_eq!(global.link().unwrap(), []);
    assert_eq!(target(&home.join(CLAUDE)), Some(common.clone()));

    put(&global.layout.instructions(), "rules\n");
    assert_eq!(global.link().unwrap(), []);
    assert_eq!(
        target(&home.join(CLAUDE)),
        Some(global.layout.instructions())
    );
    // Not chosen, so nothing replaces it.
    assert_eq!(target(&home.join(CODEX)), Some(common));
}

#[test]
fn what_the_person_put_there_stays_and_the_others_go_on() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(
        &home,
        &[Provider::ClaudeCode, Provider::Codex, Provider::Omp],
    );
    let source = global.layout.instructions();
    put(&source, "rules\n");
    put(&home.join(CLAUDE), "mine\n");
    let outside = home.join("dotfiles/AGENTS.md");
    put(&outside, "theirs\n");
    hand_link(&outside, &home.join(CODEX));

    let issues = global.link().unwrap();

    assert_eq!(
        codes(&issues),
        [
            "skill.global.instructions_taken",
            "skill.global.instructions_taken"
        ]
    );
    for issue in &issues {
        assert!(issue.fix.contains(source.as_str()), "{}", issue.fix);
    }
    assert_eq!(
        fs::read_text(&home.join(CLAUDE)).unwrap().as_deref(),
        Some("mine\n")
    );
    assert_eq!(target(&home.join(CODEX)), Some(outside));
    assert_eq!(target(&home.join(OMP)), Some(source));
}

#[test]
fn a_source_that_is_not_a_plain_file_is_not_linked_and_loses_its_link() {
    type Spoil = fn(&Utf8Path, &Utf8Path);
    let cases: [(&str, Spoil); 4] = [
        ("`instructions/` is a link", |home, file| {
            let folder = file.parent().unwrap();
            fs_err::rename(folder, home.join("elsewhere")).unwrap();
            symlink(home.join("elsewhere"), folder).unwrap();
        }),
        ("it is a link", |home, file| {
            put(&home.join("other.md"), "other\n");
            fs::remove_file(file).unwrap();
            symlink(home.join("other.md"), file).unwrap();
        }),
        ("it is not a file", |_, file| {
            fs::remove_file(file).unwrap();
            fs::ensure_dir(file).unwrap();
        }),
        (
            "`instructions/` is a git repository of its own",
            |_, file| {
                fs::ensure_dir(&file.parent().unwrap().join(".git")).unwrap();
            },
        ),
    ];
    for (why, spoil) in cases {
        let (_guard, home) = canonical_temp_dir();
        let global = open(&home, &[Provider::ClaudeCode]);
        let source = global.layout.instructions();
        put(&source, "rules\n");
        global.link().unwrap();
        assert!(target(&home.join(CLAUDE)).is_some(), "{why}");
        spoil(&home, &source);

        let issues = global.link().unwrap();

        assert_eq!(
            codes(&issues),
            ["skill.global.instructions_unsafe"],
            "{why}"
        );
        let issue = issues.first().unwrap();
        assert_eq!(issue.subject, source.as_str());
        assert!(issue.what.ends_with(why), "{}", issue.what);
        assert!(gone(&home.join(CLAUDE)), "{why}");
    }
}

#[test]
fn a_folder_that_cannot_be_written_does_not_stop_the_other_agents() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode, Provider::Codex]);
    put(&global.layout.instructions(), "rules\n");
    put(&home.join(".codex"), "file");

    let issues = global.link().unwrap();

    assert_eq!(codes(&issues), ["skill.global.instructions_failed"]);
    assert_eq!(issues.first().unwrap().subject, home.join(CODEX).as_str());
    assert_eq!(
        target(&home.join(CLAUDE)),
        Some(global.layout.instructions())
    );
}

#[test]
fn a_file_an_active_profile_installed_stays_as_it_is() {
    let (_guard, home) = canonical_temp_dir();
    let layout = crate::store::layout::GlobalLayout::at(&home);
    let id = "0b0f6a3e-2f0a-4c1d-9a55-4f6f1f0a7c11";
    let identity = format!("origin-sha256:{}", "b".repeat(64));
    let oid = "a".repeat(40);
    let missing = serde_json::json!({"kind": "missing"});
    let receipt = serde_json::json!({
        "schema": 1, "receipt_id": id, "repo_identity": identity, "oid": oid,
        "prior_receipt_id": null, "operation": "apply",
        "targets": [{
            "provider": "claude", "kind": "instructions", "skill_id": null,
            "path": home.join(CLAUDE), "before": missing, "after": missing,
            "file_before": missing, "file_after": missing
        }]
    });
    let active = serde_json::json!({
        "schema": 1, "transaction_id": "t1",
        "active": {"repo_identity": identity, "oid": oid, "receipt_id": id}
    });
    put(
        &layout
            .root()
            .join(format!("profile/receipts/{id}/receipt.json")),
        &receipt.to_string(),
    );
    put(
        &layout.root().join("profile/active.json"),
        &active.to_string(),
    );
    put(&home.join(CLAUDE), "from the profile\n");
    let global = open(&home, &[Provider::ClaudeCode, Provider::Codex]);
    put(&global.layout.instructions(), "rules\n");

    let issues = global.link().unwrap();

    assert_eq!(codes(&issues), ["skill.global.instructions_profile"]);
    assert_eq!(
        fs::read_text(&home.join(CLAUDE)).unwrap().as_deref(),
        Some("from the profile\n")
    );
    assert_eq!(
        target(&home.join(CODEX)),
        Some(global.layout.instructions())
    );
}

#[test]
fn the_doctor_names_a_missing_a_broken_and_a_taken_place() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(
        &home,
        &[Provider::ClaudeCode, Provider::Codex, Provider::Omp],
    );
    put(&global.layout.instructions(), "rules\n");
    let broken = global.layout.repo().join("instructions/gone.md");
    hand_link(&broken, &home.join(CODEX));
    put(&home.join(OMP), "mine\n");
    drop(global);

    let problems = crate::action::global::doctor(&ctx(&home))
        .unwrap()
        .value
        .problems;

    let mut found: Vec<(&str, &str)> = problems
        .iter()
        .map(|problem| (problem.code, problem.subject.as_str()))
        .collect();
    found.sort_unstable();
    let (claude, codex, omp) = (home.join(CLAUDE), home.join(CODEX), home.join(OMP));
    assert_eq!(
        found,
        [
            ("skill.global.instructions_taken", omp.as_str()),
            ("skill.global.link_stale", claude.as_str()),
            ("skill.global.link_stale", codex.as_str()),
        ]
    );
}

#[test]
fn a_source_that_cannot_be_read_leaves_every_link() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode]);
    let source = global.layout.instructions();
    put(&source, "rules\n");
    global.link().unwrap();
    // A folder that links to itself cannot be looked into.
    let folder = source.parent().unwrap();
    fs_err::remove_dir_all(folder).unwrap();
    symlink(folder, folder).unwrap();

    let issues = global.link().unwrap();

    assert_eq!(codes(&issues), ["skill.global.instructions_unchecked"]);
    assert_eq!(issues.first().unwrap().subject, source.as_str());
    assert_eq!(target(&home.join(CLAUDE)), Some(source));
}

#[test]
fn the_doctor_says_when_a_profile_keeps_the_links_from_being_checked() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode]);
    put(&global.layout.instructions(), "rules\n");
    put(&global.layout.root().join("profile/active.json"), "broken");
    drop(global);

    let problems = crate::action::global::doctor(&ctx(&home))
        .unwrap()
        .value
        .problems;

    assert!(
        problems
            .iter()
            .any(|problem| problem.code == "skill.global.instructions_unchecked"),
        "{problems:?}"
    );
}

#[test]
fn a_configured_folder_gets_the_link_beside_the_usual_one() {
    let (_guard, home) = canonical_temp_dir();
    drop(open(&home, &[Provider::ClaudeCode, Provider::Codex]));
    let (claude, codex) = (home.join("work/claude"), home.join("work/codex"));
    let ctx = ctx(&home).with_config_roots(BTreeMap::from([
        (Provider::ClaudeCode, claude.clone()),
        (Provider::Codex, codex.clone()),
    ]));
    let mut global = Global::write(&ctx).unwrap();
    let source = global.layout.instructions();
    put(&source, "rules\n");
    let places = [
        home.join(CLAUDE),
        home.join(CODEX),
        claude.join("CLAUDE.md"),
        codex.join("AGENTS.md"),
    ];

    assert_eq!(global.link().unwrap(), []);
    for place in &places {
        assert_eq!(target(place), Some(source.clone()), "{place}");
    }

    // Only the override in the folder Codex reads hides the instructions.
    put(&home.join(".codex/AGENTS.override.md"), "unread\n");
    assert_eq!(global.link().unwrap(), []);
    put(&codex.join("AGENTS.override.md"), "override\n");
    let issues = global.link().unwrap();
    assert_eq!(codes(&issues), ["skill.global.instructions_hidden"]);
    assert_eq!(
        issues.first().unwrap().subject,
        codex.join("AGENTS.md").as_str()
    );

    global.config.providers.clear();
    assert_eq!(global.link().unwrap(), []);
    for place in &places {
        assert!(gone(place), "{place}");
    }
}
