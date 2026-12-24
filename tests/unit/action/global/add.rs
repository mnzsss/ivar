#![allow(clippy::expect_used, clippy::unwrap_used)]

use crate::action::confirm::fixed_select;
use crate::action::global::{Change, add};
use crate::infra::fs;

use super::super::fixture::{Machine, OLD, from};

#[test]
fn a_skill_is_a_pointer_in_the_repository_and_whole_in_the_agent() {
    let machine = Machine::new();
    let report = add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    assert_eq!(report.value.change, Change::Added);
    let pointer = machine.keeps("lint").unwrap();
    assert_eq!(
        pointer,
        format!(
            "---\nname: lint\ndescription: External skill from owner/toolkit\nsource:\n  repo: owner/toolkit\n  path: skills/lint\n  ref: HEAD\n  sha: \"{OLD}\"\n---\n"
        )
    );
    assert_eq!(
        machine.reads("lint").unwrap(),
        format!("---\nname: lint\ndescription: from upstream\n---\n\nlint at {OLD}\n")
    );
    assert_eq!(
        crate::infra::fs::read_text(&machine.home.join(".claude/skills/lint/rules.md"))
            .unwrap()
            .as_deref(),
        Some("rules")
    );
}

#[test]
fn a_skill_at_the_root_of_its_repository_says_so() {
    let machine = Machine::new();
    let mut input = from("https://github.com/owner/humanizer", None);
    input.ref_ = Some("v1.0".to_owned());
    add(&machine.ctx, &input).unwrap();
    let pointer = machine.keeps("humanizer").unwrap();
    assert!(pointer.contains("  path: '.'\n  ref: v1.0\n"), "{pointer}");
    assert!(pointer.contains(&format!("sha: \"{OLD}\"")), "{pointer}");
    assert_eq!(
        crate::infra::fs::read_text(&machine.layout().download_hash("humanizer", OLD))
            .unwrap()
            .unwrap()
            .lines()
            .nth(1),
        Some(".")
    );
}

#[test]
fn a_name_that_is_taken_stays_and_the_others_are_added() {
    let machine = Machine::new();
    crate::action::global::create(
        &machine.ctx,
        &crate::action::skill::create::CreateInput {
            id: "lint".to_owned(),
            description: "mine".to_owned(),
            hall: false,
        },
    )
    .unwrap();
    let report = add(&machine.ctx, &from("owner/toolkit", None)).unwrap();
    assert_eq!(report.value.unchanged, ["lint"]);
    assert!(machine.keeps("fmt").is_some());
}

#[test]
fn a_file_in_the_place_of_a_skill_stays() {
    let machine = Machine::new();
    fs::ensure_dir(&machine.layout().skills()).unwrap();
    fs::write_text(&machine.layout().skill("lint"), "keep").unwrap();
    let report = add(&machine.ctx, &from("owner/toolkit", None)).unwrap();
    assert_eq!(report.value.unchanged, ["lint"]);
    assert_eq!(
        fs::read_text(&machine.layout().skill("lint"))
            .unwrap()
            .as_deref(),
        Some("keep")
    );
    assert!(machine.keeps("fmt").is_some());
}

#[test]
fn nothing_is_added_when_one_of_the_skills_is_refused() {
    let mut machine = Machine::new();
    machine.ctx = machine
        .ctx
        .clone()
        .with_confirm(fixed_select(true, vec![0, 1]));
    let mut input = from("owner/hostile", None);
    input.path = Some("skills".to_owned());
    let error = add(&machine.ctx, &input).unwrap_err();
    assert_eq!(error.code, "skill.add.copy_failed");
    assert!(
        error.what.contains("evil") && error.what.contains("hosts.md"),
        "{}",
        error.what
    );
    assert!(machine.keeps("good").is_none());
    assert!(machine.reads("good").is_none());
}

#[test]
fn hall_options_and_non_repository_sources_are_refused_before_setup() {
    for (repo, repos, code) in [
        (
            "owner/toolkit",
            vec!["api".to_owned()],
            "skill.global.hall_option",
        ),
        ("../user", vec![], "skill.add.invalid_source"),
    ] {
        let machine = Machine::new();
        let mut input = from(repo, None);
        input.repos = repos;
        let error = add(&machine.ctx, &input).unwrap_err();
        assert_eq!(error.code, code);
        assert!(!machine.home.join(".ivar").exists());
    }
}

#[test]
fn two_folders_of_one_name_are_two_skills() {
    let machine = Machine::new();
    add(&machine.ctx, &from("owner/twins", Some("skills/one/lint"))).unwrap();
    let target = machine.layout().download("lint", OLD);
    fs::remove_path(&machine.layout().skill("lint")).unwrap();
    add(&machine.ctx, &from("owner/twins", Some("skills/two/lint"))).unwrap();
    assert_eq!(
        fs::read_text(&target.join("which.md")).unwrap().as_deref(),
        Some("two")
    );
    assert_eq!(
        fs::read_text(&machine.home.join(".claude/skills/lint/which.md"))
            .unwrap()
            .as_deref(),
        Some("two")
    );
}

#[test]
fn a_downloaded_version_with_edits_is_kept() {
    let machine = Machine::new();
    add(&machine.ctx, &from("owner/twins", Some("skills/one/lint"))).unwrap();
    let target = machine.layout().download("lint", OLD);
    fs::write_text(&target.join("which.md"), "personal edit").unwrap();
    fs::remove_path(&machine.layout().skill("lint")).unwrap();
    add(&machine.ctx, &from("owner/twins", Some("skills/two/lint"))).unwrap();
    assert_eq!(
        fs::read_text(&target.join("which.md")).unwrap().as_deref(),
        Some("personal edit")
    );
}

#[test]
fn the_categories_chosen_are_kept_with_the_skill() {
    let machine = Machine::new();
    let mut input = from("owner/grouped", None);
    input.categories.push("web".to_owned());
    add(&machine.ctx, &input).unwrap();
    assert!(
        machine
            .keeps("css")
            .unwrap()
            .contains("  categories:\n  - web")
    );
}

#[test]
fn a_skill_that_comes_back_is_enabled() {
    let machine = Machine::new();
    add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    crate::action::global::disable(
        &machine.ctx,
        &crate::action::skill::toggle::ToggleInput {
            skill: "lint".to_owned(),
        },
    )
    .unwrap();
    fs::remove_path(&machine.layout().skill("lint")).unwrap();
    add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    assert!(
        !crate::action::global::Global::read(&machine.ctx)
            .unwrap()
            .config
            .disabled
            .contains("lint")
    );
}
