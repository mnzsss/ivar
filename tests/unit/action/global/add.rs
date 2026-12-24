#![allow(clippy::expect_used, clippy::unwrap_used)]

use camino::Utf8PathBuf;

use crate::action::Ctx;
use crate::action::confirm::{Confirm, SelectOption, fixed_select};
use crate::action::global::{Change, Global, add};
use crate::error::Failure;
use crate::infra::fs;

use super::super::fixture::{Machine, OLD, external, from, pack, upstream_skill};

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

/// A repository whose skill differs from `notes` only in case.
fn shouting(_: &str, commit: &str) -> Result<Vec<u8>, Failure> {
    pack(|base| upstream_skill(&base.join("skills/Notes"), "Notes", commit))
}

#[test]
fn a_name_the_disk_takes_for_another_one_stays() {
    let mut machine = Machine::new();
    machine.author("notes");
    let own = machine.keeps("notes");
    let one_folder = machine.layout().skill("Notes").exists();
    machine.ctx = machine.ctx.clone().with_tarball_fetcher(shouting);

    let report = add(&machine.ctx, &from("owner/shouting", None)).unwrap();

    let added = report
        .value
        .skills
        .iter()
        .map(|s| s.id.as_str())
        .collect::<Vec<_>>();
    if one_folder {
        assert_eq!(report.value.unchanged, ["Notes"]);
        assert!(added.is_empty());
    } else {
        assert_eq!(added, ["Notes"]);
    }
    assert_eq!(machine.keeps("notes"), own);
}

/// Creates `lint` while it is being asked, and picks every option.
#[derive(Debug)]
struct CreatesMeanwhile(Ctx);

impl Confirm for CreatesMeanwhile {
    fn confirm(&self, _: &str, _: Option<&str>) -> Result<bool, Failure> {
        Ok(true)
    }

    fn select_many(&self, _: &str, options: &[SelectOption]) -> Result<Vec<usize>, Failure> {
        crate::action::global::create(
            &self.0,
            &crate::action::skill::create::CreateInput {
                id: "lint".to_owned(),
                description: "mine".to_owned(),
                hall: false,
            },
        )?;
        Ok((0..options.len()).collect())
    }

    fn select_one(&self, _: &str, _: &[SelectOption]) -> Result<Option<usize>, Failure> {
        Ok(None)
    }
}

#[test]
fn a_name_taken_while_the_person_chooses_stays() {
    let mut machine = Machine::new();
    let meanwhile = CreatesMeanwhile(machine.ctx.clone());
    machine.ctx = machine
        .ctx
        .clone()
        .with_confirm(std::sync::Arc::new(meanwhile));

    let report = add(&machine.ctx, &from("owner/toolkit", None)).unwrap();

    assert_eq!(report.value.unchanged, ["lint"]);
    let kept = machine.keeps("lint").unwrap();
    assert!(
        kept.contains("description: mine") && !kept.contains("source:"),
        "{kept}"
    );
    assert!(machine.keeps("fmt").unwrap().contains("source:"));
}

#[test]
fn a_pointer_never_replaces_what_is_there() {
    let machine = Machine::new();
    let global = Global::write(&machine.ctx).unwrap();
    fs::ensure_dir(&global.layout.staging()).unwrap();
    let folder = global.layout.skill("lint");
    fs::ensure_dir(&folder).unwrap();
    fs::write_text(&folder.join("ideas.md"), "keep").unwrap();

    assert!(global.write_pointer("lint", &external()).is_err());

    assert_eq!(fs::read_dir(&folder).unwrap(), [folder.join("ideas.md")]);
    assert_eq!(
        fs::read_text(&folder.join("ideas.md")).unwrap().as_deref(),
        Some("keep")
    );
}

/// A repository with a skill that has a link to its own folder.
fn spinning(_: &str, commit: &str) -> Result<Vec<u8>, Failure> {
    pack(|base| {
        let skill = base.join("skills/spin");
        upstream_skill(&skill, "spin", commit);
        fs::create_symlink(&Utf8PathBuf::from("."), &skill.join("again")).unwrap();
    })
}

#[test]
fn a_skill_that_links_to_itself_says_why_it_cannot_be_copied() {
    let mut machine = Machine::new();
    machine.ctx = machine.ctx.clone().with_tarball_fetcher(spinning);

    let error = add(&machine.ctx, &from("owner/spinning", None)).unwrap_err();

    assert_eq!(error.code, "skill.add.copy_failed");
    assert!(error.what.contains("`spin`"), "{}", error.what);
    assert!(error.what.contains("loop"), "{}", error.what);
    assert!(machine.keeps("spin").is_none());
}
