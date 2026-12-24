#![allow(clippy::expect_used, clippy::unwrap_used)]

use super::super::fixture::{Machine, from};
use crate::action::global;
use crate::action::skill::toggle::ToggleInput;
use crate::action::skill::update::UpdateInput;
use crate::domain::skill::ExternalRef;

#[test]
fn the_repository_gets_the_pinned_content_and_the_skill_stops_moving() {
    let machine = Machine::new();
    global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let layout = machine.layout();
    let result = global::detach(
        &machine.ctx,
        &crate::action::skill::detach::DetachInput {
            skill: "lint".into(),
        },
    )
    .unwrap();
    assert!(!machine.keeps("lint").unwrap().contains("source:"));
    assert!(layout.skill("lint/rules.md").is_file());
    assert!(
        machine
            .reads("lint")
            .unwrap()
            .contains("lint at aaaaaaaaaa")
    );
    assert!(!layout.download("lint", super::super::fixture::OLD).exists());
    let updated = global::update(&machine.ctx, &UpdateInput { skills: vec![] }).unwrap();
    assert!(!updated.value.skills.iter().any(|skill| skill.id == "lint"));
    assert_eq!(result.value.change, global::Change::Detached);
    let repeated = global::detach(
        &machine.ctx,
        &crate::action::skill::detach::DetachInput {
            skill: "lint".into(),
        },
    )
    .unwrap();
    assert_eq!(repeated.value.unchanged, vec!["lint"]);
}

#[test]
fn what_is_not_on_this_machine_is_refused_and_the_pointer_stays() {
    let machine = Machine::new();
    global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let layout = machine.layout();
    crate::infra::fs::remove_path(&layout.download("lint", super::super::fixture::OLD)).unwrap();
    let error = global::detach(
        &machine.ctx,
        &crate::action::skill::detach::DetachInput {
            skill: "lint".into(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "skill.global.not_downloaded");
    assert!(machine.keeps("lint").unwrap().contains("source:"));
}

#[test]
fn a_skill_of_the_person_s_own_is_not_replaced() {
    let machine = Machine::new();
    global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let layout = machine.layout();
    crate::infra::fs::write_text(
        &layout
            .download("lint", super::super::fixture::OLD)
            .join("rules.md"),
        "edited",
    )
    .unwrap();
    crate::infra::fs::remove_path(&layout.skill("lint")).unwrap();
    crate::infra::fs::ensure_dir(&layout.skill("lint")).unwrap();
    crate::infra::fs::write_text(
        &layout.skill("lint/SKILL.md"),
        "---\nname: lint\n---\nowned\n",
    )
    .unwrap();
    let error = global::detach(
        &machine.ctx,
        &crate::action::skill::detach::DetachInput {
            skill: "lint".into(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "skill.already_exists");
    assert!(layout.skill("lint/SKILL.md").exists());
}

#[test]
fn edited_content_survives_a_moved_or_removed_pointer() {
    for remove_pointer in [false, true] {
        let machine = Machine::new();
        global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
        let layout = machine.layout();
        let version = layout.download("lint", super::super::fixture::OLD);
        crate::infra::fs::write_text(&version.join("rules.md"), "local edit").unwrap();
        if remove_pointer {
            crate::infra::fs::remove_path(&layout.skill("lint")).unwrap();
        } else {
            let mut moved = super::super::fixture::external();
            moved.sha = Some(super::super::fixture::NEW.to_owned());
            crate::store::global::repin(&machine.keeps("lint").unwrap(), &moved).unwrap();
            crate::infra::fs::write_text(
                &layout.skill("lint/SKILL.md"),
                &crate::store::global::repin(&machine.keeps("lint").unwrap(), &moved).unwrap(),
            )
            .unwrap();
        }
        let result = global::detach(
            &machine.ctx,
            &crate::action::skill::detach::DetachInput {
                skill: "lint".into(),
            },
        );
        result.unwrap();
        assert_eq!(
            crate::infra::fs::read_text(&layout.skill("lint/rules.md"))
                .unwrap()
                .as_deref(),
            Some("local edit")
        );
        assert_eq!(
            crate::infra::fs::read_text(&layout.skill("lint/SKILL.md")).unwrap(),
            machine.reads("lint")
        );
    }
}

#[test]
fn path_mismatch_does_not_use_another_skill_with_the_same_name() {
    let machine = Machine::new();
    global::add(&machine.ctx, &from("owner/twins", Some("skills/one/lint"))).unwrap();
    let wrong = ExternalRef {
        repo: "owner/twins".into(),
        path: "skills/two/lint".into(),
        git_ref: "HEAD".into(),
        sha: Some(super::super::fixture::OLD.into()),
        categories: vec![],
    };
    let layout = machine.layout();
    let path = layout.skill("lint/SKILL.md");
    let text = machine.keeps("lint").unwrap();
    crate::infra::fs::write_text(&path, &crate::store::global::repin(&text, &wrong).unwrap())
        .unwrap();
    let error = global::detach(
        &machine.ctx,
        &crate::action::skill::detach::DetachInput {
            skill: "lint".into(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "skill.global.not_downloaded");
}

#[test]
fn header_repairs_and_fallbacks_keep_the_body() {
    for (header, expected_description) in [
        ("description: Use when: asked\n", "Use when: asked"),
        ("name: again\n", "External skill from owner/toolkit"),
        (
            "description: Does lint.\nlicense: MIT # mine\n",
            "Does lint.",
        ),
        ("name: [broken\n", "External skill from owner/toolkit"),
    ] {
        let machine = Machine::new();
        global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
        let layout = machine.layout();
        let content = layout.download("lint", super::super::fixture::OLD);
        crate::infra::fs::write_text(
            &content.join("SKILL.md"),
            &format!("---\n{header}---\n\nbody exact\n"),
        )
        .unwrap();
        global::detach(
            &machine.ctx,
            &crate::action::skill::detach::DetachInput {
                skill: "lint".into(),
            },
        )
        .unwrap();
        let text = machine.keeps("lint").unwrap();
        let parsed = crate::store::skill::parse_frontmatter(&text)
            .unwrap()
            .unwrap();
        assert_eq!(parsed.name, "lint");
        assert_eq!(parsed.description.as_deref(), Some(expected_description));
        assert!(parsed.source.is_none());
        assert!(text.ends_with("body exact\n"));
    }
}

#[test]
fn missing_skill_files_and_unterminated_headers_are_refused() {
    for header in [None, Some("---\nname: lint\nsource: x\n")] {
        let machine = Machine::new();
        global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
        let layout = machine.layout();
        let file = layout
            .download("lint", super::super::fixture::OLD)
            .join("SKILL.md");
        if let Some(text) = header {
            crate::infra::fs::write_text(&file, text).unwrap();
        } else {
            crate::infra::fs::remove_path(&file).unwrap();
        }
        let error = global::detach(
            &machine.ctx,
            &crate::action::skill::detach::DetachInput {
                skill: "lint".into(),
            },
        )
        .unwrap_err();
        assert_eq!(
            error.code,
            if header.is_some() {
                "frontmatter.unterminated_fence"
            } else {
                "skill.missing_file"
            }
        );
        assert!(machine.keeps("lint").unwrap().contains("source:"));
    }
}

#[test]
fn side_files_and_text_under_a_pointer_are_preserved() {
    let machine = Machine::new();
    global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let layout = machine.layout();
    let side = layout.skill("lint/ideas.md");
    crate::infra::fs::write_text(&side, "keep").unwrap();
    let error = global::detach(
        &machine.ctx,
        &crate::action::skill::detach::DetachInput {
            skill: "lint".into(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "skill.already_exists");
    crate::infra::fs::remove_path(&side).unwrap();
    crate::infra::fs::write_text(&layout.skill("lint/.DS_Store"), "program").unwrap();
    global::detach(
        &machine.ctx,
        &crate::action::skill::detach::DetachInput {
            skill: "lint".into(),
        },
    )
    .unwrap();

    let second = Machine::new();
    global::add(&second.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let pointer = second.keeps("lint").unwrap() + "someone wrote this\n";
    crate::infra::fs::write_text(&second.layout().skill("lint/SKILL.md"), &pointer).unwrap();
    let error = global::detach(
        &second.ctx,
        &crate::action::skill::detach::DetachInput {
            skill: "lint".into(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "skill.already_exists");
    assert!(second.keeps("lint").unwrap().contains("someone wrote this"));
}

#[test]
fn unreadable_folders_and_escaping_links_are_refused() {
    let machine = Machine::new();
    global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let layout = machine.layout();
    crate::infra::fs::write_text(
        &layout
            .download("lint", super::super::fixture::OLD)
            .join("rules.md"),
        "edit",
    )
    .unwrap();
    crate::infra::fs::write_text(
        &layout.skill("lint/SKILL.md"),
        "---\ndescription: no name\nsource: x\n---\n",
    )
    .unwrap();
    let error = global::detach(
        &machine.ctx,
        &crate::action::skill::detach::DetachInput {
            skill: "lint".into(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "skill.parse_error");

    let second = Machine::new();
    global::add(&second.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let outside = second.home.join("outside.md");
    crate::infra::fs::write_text(&outside, "outside").unwrap();
    crate::infra::fs::create_symlink(
        &outside,
        &second
            .layout()
            .download("lint", super::super::fixture::OLD)
            .join("escape.md"),
    )
    .unwrap();
    let error = global::detach(
        &second.ctx,
        &crate::action::skill::detach::DetachInput {
            skill: "lint".into(),
        },
    )
    .unwrap_err();
    assert_eq!(error.code, "fs.escaping_link");
    assert!(second.keeps("lint").unwrap().contains("source:"));
}

#[test]
fn detached_content_finishes_after_an_interruption_and_stays_disabled() {
    let machine = Machine::new();
    global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    global::disable(
        &machine.ctx,
        &ToggleInput {
            skill: "lint".into(),
        },
    )
    .unwrap();
    let layout = machine.layout();
    let saved = layout.root().join("saved-version");
    crate::infra::fs::copy_dir_within(
        &layout.download("lint", super::super::fixture::OLD),
        &saved,
        &layout.download("lint", super::super::fixture::OLD),
    )
    .unwrap();
    crate::infra::fs::write_text(&saved.join("rules.md"), "edited").unwrap();
    crate::infra::fs::write_text(
        &layout
            .download("lint", super::super::fixture::OLD)
            .join("rules.md"),
        "edited",
    )
    .unwrap();
    global::detach(
        &machine.ctx,
        &crate::action::skill::detach::DetachInput {
            skill: "lint".into(),
        },
    )
    .unwrap();
    crate::infra::fs::copy_dir_within(
        &saved,
        &layout.download("lint", super::super::fixture::OLD),
        &saved,
    )
    .unwrap();
    crate::infra::fs::write_text(
        &layout.download_hash("lint", super::super::fixture::OLD),
        "stale\nskills/lint\n",
    )
    .unwrap();
    let resumed = global::detach(
        &machine.ctx,
        &crate::action::skill::detach::DetachInput {
            skill: "lint".into(),
        },
    )
    .unwrap();
    assert_eq!(resumed.value.change, global::Change::Detached);
    assert!(!layout.download("lint", super::super::fixture::OLD).exists());
    assert!(machine.reads("lint").is_none());
}

#[test]
fn a_file_in_the_place_is_not_replaced() {
    let machine = Machine::new();
    global::add(&machine.ctx, &from("owner/toolkit", Some("skills/lint"))).unwrap();
    let layout = machine.layout();
    machine.edit("lint", "rules.md", "edited");
    crate::infra::fs::remove_path(&layout.skill("lint")).unwrap();
    crate::infra::fs::write_text(&layout.skill("lint"), "a file").unwrap();

    let error = global::detach(
        &machine.ctx,
        &crate::action::skill::detach::DetachInput {
            skill: "lint".into(),
        },
    )
    .unwrap_err();

    assert_eq!(error.code, "skill.already_exists");
    let read = |path: camino::Utf8PathBuf| crate::infra::fs::read_text(&path).unwrap();
    assert_eq!(read(layout.skill("lint")).as_deref(), Some("a file"));
    assert_eq!(
        read(
            layout
                .download("lint", super::super::fixture::OLD)
                .join("rules.md")
        )
        .as_deref(),
        Some("edited")
    );
}
