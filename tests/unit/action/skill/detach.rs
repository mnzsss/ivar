#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;

fn write_external_skill(root: &camino::Utf8Path, id: &str) {
    let dir = Layout::at(root.to_path_buf()).hall_skills().join(id);
    fs::ensure_dir(&dir).unwrap();
    let content = "---\nname: ext-skill\ndescription: An external skill\nsource:\n  repo: owner/repo\n  path: skills/ext\n  ref: main\n---\n\nThis is the body.\nIt should stay.\n";
    fs::write_text(&dir.join("SKILL.md"), content).unwrap();
}

fn write_authored_skill(root: &camino::Utf8Path, id: &str) {
    let dir = Layout::at(root.to_path_buf()).hall_skills().join(id);
    fs::ensure_dir(&dir).unwrap();
    let content = "---\nname: auth-skill\ndescription: An authored skill\n---\n\nBody only.\n";
    fs::write_text(&dir.join("SKILL.md"), content).unwrap();
}

#[test]
fn detach_removes_source_from_frontmatter_and_preserves_body() {
    let (_guard, root) = seeded_hall();
    write_external_skill(&root, "detach_me");
    let ctx = Ctx::new(root.clone());

    let report = detach(
        &ctx,
        &DetachInput {
            skill: "detach_me".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(report.value.id.as_str(), "detach_me");

    // Verify the source field is gone.
    let raw = fs::read_text(
        &root
            .join(".ivar")
            .join("skills")
            .join("detach_me")
            .join("SKILL.md"),
    )
    .unwrap()
    .unwrap();

    // Parse frontmatter and check no source.
    let fm = skill::parse_frontmatter(&raw).unwrap().unwrap();
    assert!(fm.source.is_none(), "source should be removed after detach");
    assert_eq!(fm.name, "ext-skill");
    assert_eq!(fm.description, Some("An external skill".to_owned()));
}

#[test]
fn detach_of_authored_is_a_no_op() {
    let (_guard, root) = seeded_hall();
    write_authored_skill(&root, "authored");
    let ctx = Ctx::new(root.clone());

    let report = detach(
        &ctx,
        &DetachInput {
            skill: "authored".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(report.value.id.as_str(), "authored");
    // Frontmatter unchanged (still no source).
    let raw = fs::read_text(
        &root
            .join(".ivar")
            .join("skills")
            .join("authored")
            .join("SKILL.md"),
    )
    .unwrap()
    .unwrap();
    let fm = skill::parse_frontmatter(&raw).unwrap().unwrap();
    assert!(fm.source.is_none());
}

#[test]
fn detach_rejects_a_nonexistent_skill() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root);

    let failure = detach(
        &ctx,
        &DetachInput {
            skill: "ghost".to_owned(),
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "skill.not_found");
}

#[test]
fn detach_removes_the_source_and_nothing_else() {
    let (_guard, root) = seeded_hall();
    let file = root.join(".ivar/skills/pdf/SKILL.md");
    fs::ensure_dir(file.parent().unwrap()).unwrap();
    let text = "---\nname: pdf\nlicense: MIT\nsource:\n  repo: owner/repo\n  path: skills/pdf\n  ref: main\nallowed-tools: Read\n---\n\nBody.\n---\nend";
    fs::write_text(&file, text).unwrap();

    detach(
        &Ctx::new(root),
        &DetachInput {
            skill: "pdf".to_owned(),
        },
    )
    .unwrap();

    assert_eq!(
        fs::read_text(&file).unwrap().unwrap(),
        "---\nname: pdf\nlicense: MIT\nallowed-tools: Read\n---\n\nBody.\n---\nend"
    );
}

#[test]
fn a_skill_file_that_cannot_be_written_is_reported_with_the_cause() {
    let (_guard, root) = seeded_hall();
    write_external_skill(&root, "locked");
    fs::chmod(&root.join(".ivar/skills/locked/SKILL.md"), 0o444).unwrap();

    let failure = detach(
        &Ctx::new(root),
        &DetachInput {
            skill: "locked".to_owned(),
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "skill.write_error");
    assert!(
        failure.what.contains("Permission denied"),
        "{}",
        failure.what
    );
}
