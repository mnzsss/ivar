#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::error::Status;
use crate::infra::frontmatter;
use crate::test_support::{link_exists, open_session, seeded_hall};

#[test]
fn create_writes_sk_md_with_name_and_description_frontmatter() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());

    let report = create(
        &ctx,
        CreateInput {
            id: "refactor".to_owned(),
            description: "Safely restructure code".to_owned(),
            hall: true,
        },
    )
    .unwrap();

    assert!(report.is_clean());
    let source = fs::read_text(&report.value.skill_file).unwrap().unwrap();
    let meta: serde_json::Value = frontmatter::parse::<serde_json::Value>(&source).unwrap();
    assert_eq!(meta.get("name").unwrap(), "refactor");
    assert_eq!(meta.get("description").unwrap(), "Safely restructure code");
}

#[test]
fn a_description_that_yaml_would_misread_is_still_one_text() {
    for description in ["Use when: \"asked\" # now", "- first\n- second", "yes"] {
        let (_guard, root) = seeded_hall();
        let report = create(
            &Ctx::new(root),
            CreateInput {
                id: "refactor".to_owned(),
                description: description.to_owned(),
                hall: false,
            },
        )
        .unwrap();

        let source = fs::read_text(&report.value.skill_file).unwrap().unwrap();
        let header = crate::store::skill::parse_frontmatter(&source)
            .unwrap()
            .unwrap();
        assert_eq!(header.description.as_deref(), Some(description), "{source}");
    }
}

#[test]
fn create_is_rejected_for_a_duplicate_skill() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());
    create(
        &ctx,
        CreateInput {
            id: "refactor".to_owned(),
            description: "first".to_owned(),
            hall: true,
        },
    )
    .unwrap();

    let failure = create(
        &ctx,
        CreateInput {
            id: "refactor".to_owned(),
            description: "second".to_owned(),
            hall: true,
        },
    )
    .unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
    assert_eq!(failure.code, "skill.already_exists");
}

#[test]
fn create_rejects_an_invalid_id() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root);

    let failure = create(
        &ctx,
        CreateInput {
            id: "../etc".to_owned(),
            description: "x".to_owned(),
            hall: true,
        },
    )
    .unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
    assert_eq!(failure.code, "name.not_a_segment");
}

#[test]
fn the_human_surface_names_the_skill_file() {
    let outcome = CreateOutcome {
        root: Utf8PathBuf::from("/hall"),
        id: RepoName::new("refactor").unwrap(),
        skill_file: Utf8PathBuf::from("/hall/.ivar/skills/refactor/SKILL.md"),
        sessions_refreshed: 0,
        at_root: false,
    };

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();

    assert!(
        String::from_utf8(out)
            .unwrap()
            .starts_with("Created skill `refactor` at /hall/.ivar/skills/refactor/SKILL.md\n")
    );
}

#[test]
fn create_links_the_skill_into_an_open_session() {
    let (_guard, root) = seeded_hall();
    let (_view, skills) = open_session(&root, None);
    assert!(!link_exists(&skills.join("skill-a")));

    let report = create(
        &Ctx::new(root.clone()),
        CreateInput {
            id: "skill-a".to_owned(),
            description: "d".to_owned(),
            hall: true,
        },
    )
    .unwrap();

    assert!(link_exists(&skills.join("skill-a")));
    assert_eq!(report.value.sessions_refreshed, 1);
    assert!(!link_exists(&root.join(".claude/skills/skill-a")));
}

#[test]
fn a_session_whose_profile_excludes_the_skill_stays_without_it() {
    let (_guard, root) = seeded_hall();
    let path = root.join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest.as_object_mut().unwrap().insert(
        "context".to_owned(),
        serde_json::json!({"profiles": {"lean": {"skills": {"allow": ["other"]}}}}),
    );
    std::fs::write(&path, manifest.to_string()).unwrap();
    let (_view, skills) = open_session(&root, Some("lean"));

    create(
        &Ctx::new(root),
        CreateInput {
            id: "skill-a".to_owned(),
            description: "d".to_owned(),
            hall: true,
        },
    )
    .unwrap();

    assert!(!link_exists(&skills.join("skill-a")));
}

#[test]
fn the_human_surface_says_where_the_skill_is_available() {
    let outcome = CreateOutcome {
        root: Utf8PathBuf::from("/hall"),
        id: RepoName::new("refactor").unwrap(),
        skill_file: Utf8PathBuf::from("/hall/.ivar/skills/refactor/SKILL.md"),
        sessions_refreshed: 2,
        at_root: false,
    };
    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("2 open sessions"), "{text}");
    assert!(text.contains("Not available outside a session"), "{text}");

    let at_root = CreateOutcome {
        at_root: true,
        ..outcome
    };
    let mut out = Vec::new();
    at_root.write_human(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("available at the hall root"), "{text}");
    assert!(!text.contains("Not available outside a session"), "{text}");
}
