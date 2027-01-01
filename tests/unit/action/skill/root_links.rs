#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use rstest::rstest;

use super::*;
use crate::action::Ctx;
use crate::action::skill::doctor::doctor;
use crate::action::skill::remove::{RemoveInput, remove};
use crate::action::skill::sync::sync;
use crate::domain::provider::Provider;
use crate::domain::skill::SkillRoot;
use crate::domain::skill_sync::{InstallationEntry, ProviderEntry};
use crate::test_support::seeded_hall;

const EXTERNAL: &str =
    "---\nname: ext\nsource:\n  repo: owner/repo\n  path: skills/ext\n  ref: main\n---\nv2\n";

/// A hall that shows its skills at the root, with one skill from GitHub.
fn hall() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = seeded_hall();
    expose_at_root(&root, true);
    let skill = root.join(".ivar/skills/ext");
    fs::ensure_dir(&skill).unwrap();
    fs::write_text(&skill.join("SKILL.md"), EXTERNAL).unwrap();
    (guard, root)
}

fn expose_at_root(root: &Utf8Path, on: bool) {
    let manifest = Layout::at(root.to_owned()).manifest();
    let mut raw: serde_json::Value =
        serde_json::from_str(&fs::read_text(&manifest).unwrap().unwrap()).unwrap();
    raw["skills"] = serde_json::json!({ "expose_at_root": on });
    fs::write_text(&manifest, &raw.to_string()).unwrap();
}

/// What an earlier ivar left at the root for `ext`: a copy holding `text`,
/// recorded as one.
fn earlier_copy(root: &Utf8Path, text: &str) -> Utf8PathBuf {
    let copy = root.join(".claude/skills/ext");
    fs::ensure_dir(&copy).unwrap();
    fs::write_text(&copy.join("SKILL.md"), text).unwrap();
    let mut state = State::default();
    state.installations.insert(
        "ext".to_owned(),
        InstallationEntry {
            source_path: root.join(".ivar/skills/ext"),
            source_hash: "mtime:1".to_owned(),
            installed_at: "1Z".to_owned(),
            commit_sha: None,
            providers: [(
                TargetId::Claude,
                ProviderEntry {
                    target_path: ".claude/skills/ext".into(),
                    rendered_hash: "mtime:1".to_owned(),
                    linked_at: "1Z".to_owned(),
                    mode: Some(RenderMode::Copy),
                },
            )]
            .into(),
        },
    );
    skill::write(root, SkillRoot::Hall, &state).unwrap();
    copy
}

fn link_target(path: &Utf8Path) -> Option<Utf8PathBuf> {
    match fs::read_symlink(path).unwrap() {
        fs::SymlinkTarget::Target(target) => Some(target),
        _ => None,
    }
}

#[test]
fn a_skill_from_github_is_linked_at_the_root_so_an_update_reaches_it() {
    let (_guard, root) = hall();

    let report = sync(&Ctx::new(root.clone())).unwrap();

    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(
        link_target(&root.join(".claude/skills/ext")),
        Some(root.join(".ivar/skills/ext"))
    );
}

#[test]
fn a_failed_root_link_names_the_path_and_system_cause() {
    let (_guard, root) = hall();
    fs::remove_path(&root.join(".claude")).unwrap();
    fs::create_symlink(Utf8Path::new("missing-parent"), &root.join(".claude")).unwrap();

    let report = sync(&Ctx::new(root.clone())).unwrap();

    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.code == "skill.sync.step_failed")
        .unwrap();
    assert!(
        warning
            .subject
            .contains(&root.join(".claude/skills/ext").to_string())
    );
    assert!(warning.what.contains("File exists"), "{}", warning.what);
}

#[test]
fn a_failed_state_write_names_the_system_cause() {
    let (_guard, root) = hall();
    fs::ensure_dir(&root.join(".ivar/skills/state.json")).unwrap();

    let report = sync(&Ctx::new(root.clone())).unwrap();

    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.code == "skill.sync.state_write_failed")
        .unwrap();
    assert!(warning.subject.contains(".ivar/skills/state.json"));
    assert!(warning.what.contains("Is a directory"), "{}", warning.what);
}

#[test]
fn a_failed_git_exclude_write_names_the_system_cause_and_prevents_links() {
    let (_guard, root) = hall();
    crate::test_support::git(&root, &["init", "-q"]);
    fs::rename(&root.join(".git/info"), &root.join(".git/info-backup")).unwrap();
    fs::write_text(&root.join(".git/info"), "file").unwrap();

    let report = sync(&Ctx::new(root.clone())).unwrap();

    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.code == "skill.sync.exclude_failed")
        .unwrap();
    assert!(warning.subject.contains(".git/info/exclude"));
    assert!(warning.what.contains("File exists"), "{}", warning.what);
    assert!(!fs::exists(&root.join(".claude/skills/ext")).unwrap());
}

#[test]
fn a_failed_git_repository_check_names_the_system_cause_and_prevents_links() {
    let (_guard, root) = hall();
    fs::create_symlink(Utf8Path::new(".git"), &root.join(".git")).unwrap();

    let report = sync(&Ctx::new(root.clone())).unwrap();

    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.code == "skill.sync.exclude_failed")
        .unwrap();
    assert!(warning.what.contains(".git"));
    assert!(
        warning.what.contains("Too many levels") || warning.what.contains("too many symbolic"),
        "{}",
        warning.what
    );
    assert!(!fs::exists(&root.join(".claude/skills/ext")).unwrap());
}

#[test]
fn a_copy_that_is_the_same_as_the_skill_becomes_a_link() {
    let (_guard, root) = hall();
    let copy = earlier_copy(&root, EXTERNAL);
    fs::write_text(&copy.join(".DS_Store"), "left by Finder").unwrap();

    let report = sync(&Ctx::new(root.clone())).unwrap();

    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(report.value.steps, 1);
    assert_eq!(link_target(&copy), Some(root.join(".ivar/skills/ext")));
    let again = sync(&Ctx::new(root)).unwrap();
    assert_eq!(again.value.steps, 0);
}

#[test]
fn a_copy_that_is_not_the_same_stays_and_sync_and_doctor_say_what_to_do() {
    let (_guard, root) = hall();
    let copy = earlier_copy(&root, "v1, or an edit");
    let ctx = Ctx::new(root);

    let report = sync(&ctx).unwrap();

    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    assert_eq!(report.warnings[0].code, "skill.sync.root_copy_outdated");
    assert_eq!(
        fs::read_text(&copy.join("SKILL.md")).unwrap().as_deref(),
        Some("v1, or an edit")
    );
    let found = doctor(&ctx).unwrap().value.problems;
    let codes: Vec<&str> = found.iter().map(|problem| problem.code).collect();
    assert_eq!(codes, ["skill.root_copy_outdated"]);

    fs::remove_path(&copy).unwrap();
    assert!(sync(&ctx).unwrap().is_clean());
    assert!(link_target(&copy).is_some());
    assert!(doctor(&ctx).unwrap().value.problems.is_empty());
}

#[test]
fn removing_a_skill_takes_the_copy_an_earlier_ivar_made_with_it() {
    let (_guard, root) = hall();
    let copy = earlier_copy(&root, "v1");

    remove(
        &Ctx::new(root),
        &RemoveInput {
            skill: "ext".to_owned(),
        },
    )
    .unwrap();

    assert!(!fs::exists(&copy).unwrap());
}

/// What a person may do so that Claude reads ivar's skills: `.claude/skills`
/// becomes a link to `.ivar/skills`, and the skill itself is at the path where
/// ivar recorded something it made.
fn link_the_skill_dir(root: &Utf8Path) {
    let dir = root.join(".claude/skills");
    fs::ensure_dir(dir.parent().unwrap()).unwrap();
    fs::remove_path(&dir).unwrap();
    fs::create_symlink(&root.join(".ivar/skills"), &dir).unwrap();
}

#[rstest]
#[case::while_the_root_shows_the_skills(true)]
#[case::after_the_option_is_turned_off(false)]
fn a_skill_is_never_removed_as_a_copy_of_itself(#[case] exposed: bool) {
    let (_guard, root) = hall();
    earlier_copy(&root, EXTERNAL);
    link_the_skill_dir(&root);
    let skills = root.join(".ivar/skills");
    fs::ensure_dir(&skills.join("other")).unwrap();
    fs::write_text(&skills.join("other/SKILL.md"), "---\nname: other\n---\n").unwrap();
    expose_at_root(&root, exposed);
    let ctx = Ctx::new(root);
    let ext = || fs::read_text(&skills.join("ext/SKILL.md")).unwrap();

    for _ in 0..2 {
        let report = sync(&ctx).unwrap();
        assert_eq!(ext().as_deref(), Some(EXTERNAL));
        assert!(report.is_clean(), "{:?}", report.warnings);
    }
    let other = RemoveInput {
        skill: "other".to_owned(),
    };
    remove(&ctx, &other).unwrap();
    assert_eq!(ext().as_deref(), Some(EXTERNAL));
}

#[test]
fn a_skill_that_is_a_link_is_never_removed_as_the_link_to_it() {
    let (_guard, root) = hall();
    let skill = root.join(".ivar/skills/ext");
    let elsewhere = root.join("ext");
    fs::rename(&skill, &elsewhere).unwrap();
    fs::create_symlink(&elsewhere, &skill).unwrap();
    link_the_skill_dir(&root);
    let ctx = Ctx::new(root.clone());
    sync(&ctx).unwrap();

    expose_at_root(&root, false);
    sync(&ctx).unwrap();

    assert_eq!(link_target(&skill), Some(elsewhere));
}

#[test]
fn a_relative_link_somebody_put_in_the_place_of_ours_is_never_removed() {
    let (_guard, root) = hall();
    let ctx = Ctx::new(root.clone());
    sync(&ctx).unwrap();
    let link = root.join(".claude/skills/ext");
    let theirs = Utf8Path::new("../../theirs");
    fs::ensure_dir(&root.join("theirs")).unwrap();
    fs::replace_symlink(theirs, &link).unwrap();

    expose_at_root(&root, false);
    sync(&ctx).unwrap();

    assert_eq!(link_target(&link).as_deref(), Some(theirs));
}

#[test]
fn doctor_does_not_report_the_skill_itself_as_a_leftover_copy() {
    let (_guard, root) = hall();
    earlier_copy(&root, EXTERNAL);
    link_the_skill_dir(&root);
    expose_at_root(&root, false);

    let found = doctor(&Ctx::new(root)).unwrap().value.problems;

    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn doctor_reports_a_link_whose_skill_is_gone_because_sync_removes_it() {
    let (_guard, root) = hall();
    let ctx = Ctx::new(root.clone());
    sync(&ctx).unwrap();
    fs::remove_path(&root.join(".ivar/skills/ext")).unwrap();

    let found = doctor(&ctx).unwrap().value.problems;

    let codes: Vec<&str> = found.iter().map(|problem| problem.code).collect();
    assert_eq!(codes, ["skill.root_link_stale"]);
    sync(&ctx).unwrap();
    assert_eq!(link_target(&root.join(".claude/skills/ext")), None);
}

#[test]
fn a_link_recorded_on_another_machine_is_still_a_hall_link() {
    let (_guard, root) = seeded_hall();
    crate::test_support::legacy_root_link(&root, "ivar-foo", TargetId::Claude);
    fs::ensure_dir(&root.join(".ivar/skills/ivar-foo")).unwrap();
    let mut state = skill::read(&root, SkillRoot::Hall).unwrap().unwrap();
    state.installations.get_mut("ivar-foo").unwrap().source_path =
        "/home/somebody-else/hall/.ivar/skills/ivar-foo".into();
    skill::write(&root, SkillRoot::Hall, &state).unwrap();
    // Not recorded by ivar, so not protected.
    fs::ensure_dir(&root.join(".claude/skills/ivar-bar")).unwrap();

    let found = hall_entries(&Layout::at(root), Provider::ClaudeCode);

    assert_eq!(found.links, BTreeSet::from(["ivar-foo".to_owned()]));
    assert!(found.own.is_empty());
}

#[cfg(unix)]
#[test]
fn a_hand_made_link_to_a_hall_skill_is_a_hall_entry_without_a_record() {
    let (_guard, root) = seeded_hall();
    let skill = root.join(".ivar/skills/ivar-foo");
    fs::ensure_dir(&skill).unwrap();
    fs::ensure_dir(&root.join(".claude/skills")).unwrap();
    fs::create_symlink(&skill, &root.join(".claude/skills/ivar-foo")).unwrap();

    let found = hall_entries(&Layout::at(root), Provider::ClaudeCode);

    assert_eq!(found.links, BTreeSet::from(["ivar-foo".to_owned()]));
    assert!(found.own.is_empty());
}

#[test]
fn a_skill_seen_through_a_linked_skill_dir_is_protected_before_any_record() {
    let (_guard, root) = seeded_hall();
    fs::ensure_dir(&root.join(".ivar/skills/ivar-foo")).unwrap();
    link_the_skill_dir(&root);

    let found = hall_entries(&Layout::at(root), Provider::ClaudeCode);

    assert_eq!(found.links, BTreeSet::from(["ivar-foo".to_owned()]));
    assert_eq!(found.own, found.links);
}
