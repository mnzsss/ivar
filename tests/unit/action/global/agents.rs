#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::os::unix::fs::symlink;

use super::*;
use crate::action::Ctx;
use crate::domain::provider::Provider;
use crate::store::global as store;
use crate::test_support::canonical_temp_dir;

const SKILL: &str = "---\nname: notes\ndescription: Take notes\n---\nbody\n";

fn open(home: &Utf8Path, providers: &[Provider]) -> Global {
    let ctx = Ctx::new(home.to_owned()).with_home(Some(home.to_owned()));
    let mut global = Global::write(&ctx).unwrap();
    global.config.providers = BTreeSet::from_iter(providers.iter().copied());
    store::write_config(&global.layout, &global.config).unwrap();
    global
}

fn add(global: &Global, id: &str) {
    let dir = global.layout.skill(id);
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(&dir.join("SKILL.md"), SKILL).unwrap();
}

fn codes(issues: &[Issue]) -> Vec<&'static str> {
    issues.iter().map(|issue| issue.code).collect()
}

#[test]
fn a_session_is_let_into_the_folders_of_the_chosen_agents_only() {
    let (_guard, home) = canonical_temp_dir();
    let _global = open(&home, &[Provider::ClaudeCode]);
    let ctx = Ctx::new(home.clone()).with_home(Some(home.clone()));
    let roots = folders_to_write(&ctx).unwrap();
    assert_eq!(
        roots,
        [home.join(".ivar/global/repo/skills"), home.join(".claude/skills")]
    );
    assert!(home.join(".ivar/global/repo/skills").is_dir());
    assert!(home.join(".claude/skills").is_dir());
    assert!(!home.join(Provider::Codex.user_skills_dir()).exists());
}

#[test]
fn without_the_global_folder_there_is_an_error() {
    let (_guard, home) = canonical_temp_dir();
    fs::write_text(&home.join(".ivar"), "file").unwrap();
    let ctx = Ctx::new(home.clone()).with_home(Some(home));
    assert!(folders_to_write(&ctx).is_err());
}

#[test]
fn a_link_in_the_place_of_an_agents_folder_is_let_in_only_to_another_agents_folder() {
    let (_guard, home) = canonical_temp_dir();
    let private = home.join("private");
    fs::ensure_dir(&private).unwrap();
    let claude = home.join(".claude/skills");
    fs::ensure_dir(claude.parent().unwrap()).unwrap();
    symlink(&private, &claude).unwrap();
    let ctx = Ctx::new(home.clone()).with_home(Some(home.clone()));
    let mut global = Global::write(&ctx).unwrap();
    global.config.providers = BTreeSet::from([Provider::ClaudeCode]);
    store::write_config(&global.layout, &global.config).unwrap();
    drop(global);
    assert_eq!(folders_to_write(&ctx).unwrap(), [home.join(".ivar/global/repo/skills")]);

    fs::remove_file(&claude).unwrap();
    let agents = home.join(Provider::Codex.user_skills_dir());
    fs::ensure_dir(&agents).unwrap();
    symlink(&agents, &claude).unwrap();
    assert_eq!(
        folders_to_write(&ctx).unwrap(),
        [home.join(".ivar/global/repo/skills"), agents]
    );
}

#[test]
fn a_folder_that_cannot_be_made_does_not_close_the_others() {
    let (_guard, home) = canonical_temp_dir();
    fs::ensure_dir(&home.join(".claude")).unwrap();
    fs::write_text(&home.join(".claude/skills"), "file").unwrap();
    let ctx = Ctx::new(home.clone()).with_home(Some(home.clone()));
    let mut global = Global::write(&ctx).unwrap();
    global.config.providers = BTreeSet::from([Provider::ClaudeCode, Provider::Codex]);
    store::write_config(&global.layout, &global.config).unwrap();
    drop(global);
    assert_eq!(
        folders_to_write(&ctx).unwrap(),
        [
            home.join(".ivar/global/repo/skills"),
            home.join(Provider::Codex.user_skills_dir())
        ]
    );
}

#[test]
fn a_skill_reaches_the_chosen_agents_and_no_other() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode, Provider::Codex]);
    add(&global, "notes");

    assert!(global.link().unwrap().is_empty());

    for dir in [".claude/skills", Provider::Codex.user_skills_dir()] {
        let text = fs::read_text(&home.join(dir).join("notes/SKILL.md")).unwrap();
        assert_eq!(text.as_deref(), Some(SKILL));
    }
    assert!(!home.join(".config/opencode/skills").exists());
}

#[test]
fn an_agent_that_is_no_longer_chosen_loses_only_what_ivar_installed() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode, Provider::Codex]);
    add(&global, "notes");
    global.link().unwrap();
    let codex = home.join(Provider::Codex.user_skills_dir());
    fs::ensure_dir(&codex.join("mine")).unwrap();
    symlink("/elsewhere", codex.join("theirs")).unwrap();

    let mut global = global;
    global.config.providers = BTreeSet::from([Provider::ClaudeCode]);
    assert!(global.link().unwrap().is_empty());

    assert!(!codex.join("notes").exists());
    assert!(codex.join("mine").is_dir());
    assert!(codex.join("theirs").symlink_metadata().is_ok());
    assert!(home.join(".claude/skills/notes").exists());
}

#[test]
fn a_disabled_or_deleted_skill_leaves_the_agents() {
    let (_guard, home) = canonical_temp_dir();
    let mut global = open(&home, &[Provider::ClaudeCode, Provider::Codex]);
    add(&global, "notes");
    add(&global, "gone");
    global.link().unwrap();
    global.config.disabled.insert("notes".to_owned());
    fs::remove_path(&global.layout.skill("gone")).unwrap();

    assert!(global.link().unwrap().is_empty());

    for dir in [".claude/skills", Provider::Codex.user_skills_dir()] {
        assert!(home.join(dir).join("notes").symlink_metadata().is_err());
        assert!(home.join(dir).join("gone").symlink_metadata().is_err());
    }
}

#[test]
fn a_name_that_is_taken_stays_and_the_others_are_installed() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode]);
    add(&global, "notes");
    add(&global, "other");
    let theirs = home.join(".claude/skills/notes");
    fs::ensure_dir(&theirs).unwrap();
    fs::write_text(&theirs.join("SKILL.md"), "mine").unwrap();

    let issues = global.link().unwrap();

    assert_eq!(codes(&issues), ["skill.global.name_taken"]);
    assert_eq!(issues.first().unwrap().subject, "notes");
    assert_eq!(
        fs::read_text(&theirs.join("SKILL.md")).unwrap().as_deref(),
        Some("mine")
    );
    assert!(home.join(".claude/skills/other/SKILL.md").exists());
}

#[test]
fn a_skill_with_a_link_out_of_its_folder_is_taken_away() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode]);
    add(&global, "notes");
    global.link().unwrap();
    symlink(
        "../../../../../secret",
        global.layout.skill("notes").join("leak"),
    )
    .unwrap();

    let issues = global.link().unwrap();

    assert_eq!(codes(&issues), ["skill.global.unsafe_link"]);
    assert!(
        issues
            .first()
            .unwrap()
            .what
            .contains("leads outside the skill")
    );
    assert!(
        home.join(".claude/skills/notes")
            .symlink_metadata()
            .is_err()
    );
}

#[test]
fn a_header_broken_by_an_edit_does_not_take_the_skill_away() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode]);
    add(&global, "notes");
    global.link().unwrap();
    fs::write_text(&global.layout.skill("notes").join("SKILL.md"), "---\n: [\n").unwrap();
    assert_eq!(global.skills().unwrap().unreadable.len(), 1);

    assert!(global.link().unwrap().is_empty());

    assert!(home.join(".claude/skills/notes").exists());
}

#[test]
fn two_agents_that_share_a_real_folder_count_as_one() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode]);
    add(&global, "notes");
    fs::ensure_dir(&home.join(".claude/skills")).unwrap();
    let shared = home.join(Provider::Codex.user_skills_dir());
    fs::ensure_dir(shared.parent().unwrap()).unwrap();
    symlink(home.join(".claude/skills"), &shared).unwrap();

    let folders = global.agent_folders();
    assert_eq!(
        folders.iter().filter(|f| f.chosen).count(),
        1,
        "{folders:?}"
    );
    assert!(global.link().unwrap().is_empty());

    let mut other = global;
    other.config.providers = BTreeSet::from([Provider::Codex]);
    assert!(other.link().unwrap().is_empty());
    assert!(home.join(".claude/skills/notes").exists());
}

#[test]
fn a_home_reached_through_a_link_is_the_same_home() {
    let (_guard, base) = canonical_temp_dir();
    fs::ensure_dir(&base.join("data/me")).unwrap();
    symlink(base.join("data/me"), base.join("me")).unwrap();
    let home = base.join("me");
    let global = open(&home, &[Provider::ClaudeCode]);
    add(&global, "notes");
    assert!(global.link().unwrap().is_empty());

    drop(global);
    let again = open(&home, &[Provider::ClaudeCode]);
    assert!(again.link().unwrap().is_empty());
    assert!(home.join(".claude/skills/notes/SKILL.md").exists());
}

#[test]
fn a_folder_that_cannot_be_written_does_not_stop_the_other_agents() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode, Provider::Codex]);
    add(&global, "notes");
    fs::write_text(&home.join(".claude"), "a file").unwrap();

    let issues = global.link().unwrap();

    assert_eq!(codes(&issues), ["skill.global.folder_failed"]);
    assert!(
        issues.first().unwrap().what.contains("Not a directory"),
        "{issues:?}"
    );
    let codex = home.join(Provider::Codex.user_skills_dir());
    assert!(codex.join("notes/SKILL.md").exists());
}

#[test]
fn a_link_already_right_is_not_made_again() {
    use std::os::unix::fs::MetadataExt;
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode]);
    add(&global, "notes");
    global.link().unwrap();
    let link = home.join(".claude/skills/notes");
    let before = (
        std::fs::read_link(&link).unwrap(),
        std::fs::symlink_metadata(&link).unwrap().ino(),
    );

    global.link().unwrap();

    let after = (
        std::fs::read_link(&link).unwrap(),
        std::fs::symlink_metadata(&link).unwrap().ino(),
    );
    assert_eq!(before, after);
}

#[test]
fn one_step_that_fails_does_not_stop_the_next_ones() {
    let (_guard, home) = canonical_temp_dir();
    let global = open(&home, &[Provider::ClaudeCode]);
    add(&global, "old");
    global.link().unwrap();
    let long = "a".repeat(250);
    add(&global, &long);
    add(&global, "zeta");
    fs::remove_path(&global.layout.skill("old")).unwrap();

    let issues = global.link().unwrap();

    assert_eq!(codes(&issues), ["skill.global.folder_failed"]);
    let folder = home.join(".claude/skills");
    assert!(folder.join("zeta/SKILL.md").exists());
    assert!(folder.join("old").symlink_metadata().is_err());
}

fn ours(name: &str) -> Found {
    Found::Link(Utf8PathBuf::from(format!("/g/skills/{name}")))
}

/// A disk that ignores case: `Notes` is the entry `notes`.
fn ignoring_case(name: &str) -> Option<String> {
    (name.to_lowercase() == "notes").then(|| "notes".to_owned())
}

#[test]
fn the_disk_decides_that_two_spellings_are_one_name() {
    let wanted = BTreeMap::from([("Notes".to_owned(), Wanted::Link("/g/skills/Notes".into()))]);

    let mut theirs = BTreeMap::from([("notes".to_owned(), Found::Other)]);
    claim_names(&mut theirs, wanted.keys(), ignoring_case);
    let plan = plan_links(Utf8Path::new("/g"), &wanted, &theirs);
    assert_eq!(plan.taken, ["Notes"]);
    assert!(plan.steps.is_empty());

    let mut ivars = BTreeMap::from([("notes".to_owned(), ours("notes"))]);
    claim_names(&mut ivars, wanted.keys(), ignoring_case);
    let plan = plan_links(Utf8Path::new("/g"), &wanted, &ivars);
    assert!(plan.taken.is_empty());
    assert_eq!(
        plan.steps,
        [LinkStep::Link {
            name: "Notes".to_owned(),
            target: "/g/skills/Notes".into()
        }]
    );
}

#[test]
fn on_a_disk_that_keeps_case_nothing_moves() {
    let wanted = BTreeMap::from([("Notes".to_owned(), Wanted::AsItIs)]);
    let mut found = BTreeMap::from([("notes".to_owned(), Found::Other)]);

    claim_names(&mut found, wanted.keys(), |_| None);

    assert!(found.contains_key("notes"));
}

#[test]
fn the_real_disk_agrees_with_the_rule_about_case() {
    let (_guard, home) = canonical_temp_dir();
    let probe = home.join("Probe");
    fs::write_text(&probe, "x").unwrap();
    let ignores_case = home.join("probe").exists();
    let global = open(&home, &[Provider::ClaudeCode]);
    add(&global, "notes");
    global.link().unwrap();
    let folder = home.join(".claude/skills");
    let theirs = folder.join("Notes");

    let held = held_by(&folder, &["notes".to_owned()], "Notes");

    if ignores_case {
        assert_eq!(held.as_deref(), Some("notes"));
        assert!(theirs.exists());
    } else {
        assert_eq!(held, None);
    }
}
