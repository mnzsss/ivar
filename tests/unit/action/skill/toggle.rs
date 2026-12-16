#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::domain::skill_sync::TargetId;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::test_support::{legacy_root_link, seeded_hall};

const TARGETS: [&str; 3] = [
    ".claude/skills/audit",
    ".opencode/skills/audit",
    ".omp/skills/audit",
];

fn write_skill(skills_root: Utf8PathBuf, id: &str) {
    let dir = skills_root.join(id);
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        &format!("---\nname: {id}\ndescription: d\n---\n\nBody.\n"),
    )
    .unwrap();
}

fn input(id: &str) -> ToggleInput {
    ToggleInput {
        skill: id.to_owned(),
    }
}

fn add_provider(ctx: &Ctx, name: &str) {
    crate::action::provider::add::add(
        ctx,
        &crate::action::provider::add::AddInput {
            name: name.to_owned(),
        },
    )
    .unwrap();
}

#[test]
fn disable_removes_the_targets_and_keeps_the_source() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    write_skill(layout.hall_skills(), "audit");
    let ctx = Ctx::new(root.clone());
    add_provider(&ctx, "opencode");
    add_provider(&ctx, "omp");
    for target_id in [TargetId::Claude, TargetId::OpenCode, TargetId::Omp] {
        legacy_root_link(&root, "audit", target_id);
    }
    for target in TARGETS {
        assert!(fs::exists(&root.join(target)).unwrap(), "{target}");
    }

    let outcome = disable(&ctx, &input("audit")).unwrap().value;

    assert!(outcome.changed);
    assert!(!outcome.enabled);
    assert_eq!(outcome.origin, Some(SkillRoot::Hall));
    for target in TARGETS {
        assert!(!fs::exists(&root.join(target)).unwrap(), "{target}");
    }
    assert!(fs::exists(&layout.hall_skills().join("audit/SKILL.md")).unwrap());
    assert!(fs::exists(&root.join(".ivar/skills-local/disabled.json")).unwrap());
    assert!(!fs::exists(&root.join(".ivar/skills/disabled.json")).unwrap());
}

#[test]
fn sync_does_not_bring_a_disabled_skill_back_and_enable_does() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    write_skill(layout.hall_skills_local(), "notes");
    let ctx = Ctx::new(root.clone());
    disable(&ctx, &input("notes")).unwrap();

    crate::action::skill::sync::sync(&ctx).unwrap();
    assert!(!fs::exists(&root.join(".claude/skills/notes")).unwrap());

    let outcome = enable(&ctx, &input("notes")).unwrap().value;

    assert!(outcome.changed);
    assert!(outcome.enabled);
    // Enabling brings the skill back into sessions, never to the hall root.
    assert!(!fs::exists(&root.join(".claude/skills/notes")).unwrap());
    assert!(!fs::exists(&root.join(".ivar/skills-local/disabled.json")).unwrap());
}

#[test]
fn repeating_the_current_state_changes_nothing() {
    let (_guard, root) = seeded_hall();
    write_skill(Layout::at(root.clone()).hall_skills(), "audit");
    let ctx = Ctx::new(root);

    assert!(!enable(&ctx, &input("audit")).unwrap().value.changed);
    assert!(disable(&ctx, &input("audit")).unwrap().value.changed);
    assert!(!disable(&ctx, &input("audit")).unwrap().value.changed);
}

#[test]
fn an_unknown_or_unsafe_id_is_refused() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root);

    assert_eq!(
        disable(&ctx, &input("ghost")).unwrap_err().code,
        "skill.not_found"
    );
    assert!(disable(&ctx, &input("../skills")).is_err());
}

#[test]
fn enable_clears_the_entry_of_a_skill_that_is_gone() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    write_skill(layout.hall_skills(), "audit");
    let ctx = Ctx::new(root.clone());
    disable(&ctx, &input("audit")).unwrap();
    fs::remove_path(&layout.hall_skills().join("audit")).unwrap();

    let outcome = enable(&ctx, &input("audit")).unwrap().value;

    assert!(outcome.changed);
    assert!(outcome.enabled);
    assert_eq!(outcome.origin, None);
    assert!(!fs::exists(&root.join(".ivar/skills-local/disabled.json")).unwrap());
}

#[test]
fn disable_of_a_skill_that_is_gone_is_still_refused() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    write_skill(layout.hall_skills(), "audit");
    let ctx = Ctx::new(root.clone());
    disable(&ctx, &input("audit")).unwrap();
    fs::remove_path(&layout.hall_skills().join("audit")).unwrap();

    assert_eq!(
        disable(&ctx, &input("audit")).unwrap_err().code,
        "skill.not_found"
    );
}

/// Materialise a discovery session under the hall's default provider, the way
/// `session start` does, and return its view dir and the skills dir in it.
fn open_session(
    root: &camino::Utf8Path,
    profile: Option<&str>,
) -> (camino::Utf8PathBuf, camino::Utf8PathBuf) {
    let layout = crate::store::layout::Layout::at(root.to_owned());
    let manifest = crate::store::manifest::Manifest::read(&layout)
        .unwrap()
        .unwrap();
    let provider = manifest.providers().default_provider();
    let view = layout.discovery_session(
        &crate::domain::name::SessionId::new("0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b").unwrap(),
    );
    let mut state = crate::domain::session::SessionState::new(provider, "2026-01-01T00:00:00Z");
    state.profile = profile.map(str::to_owned);
    crate::action::session::view::materialise(&layout, &manifest, None, provider, &view).unwrap();
    state.write(&view).unwrap();
    let skills = view.join(provider.skills_dir());
    (view, skills)
}

fn link_exists(path: &camino::Utf8Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

#[test]
fn disable_unlinks_and_enable_relinks_in_an_open_session() {
    let (_guard, root) = seeded_hall();
    write_skill(root.join(".ivar/skills"), "skill-a");
    let ctx = Ctx::new(root.clone());
    let (_view, skills) = open_session(&root, None);
    assert!(link_exists(&skills.join("skill-a")));

    disable(&ctx, &input("skill-a")).unwrap();
    assert!(!link_exists(&skills.join("skill-a")));

    enable(&ctx, &input("skill-a")).unwrap();
    assert!(link_exists(&skills.join("skill-a")));
}
