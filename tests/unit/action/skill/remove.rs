#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::action::skill::sync;
use crate::domain::skill_sync::TargetId;
use crate::store::layout::Layout;
use crate::test_support::{legacy_root_link, seeded_hall};

fn write_skill(root: &camino::Utf8Path, id: &str) {
    let dir = Layout::at(root.to_path_buf()).hall_skills().join(id);
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        &format!("---\nname: {id}\ndescription: {id} skill\n---\n\nBody.\n"),
    )
    .unwrap();
}

#[test]
fn remove_deletes_the_skill_directory_and_targets() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "to_remove");
    let ctx = Ctx::new(root.clone());
    legacy_root_link(&root, "to_remove", TargetId::Claude);
    assert!(fs::exists(&root.join(".claude/skills/to_remove")).unwrap());

    let report = remove(
        &ctx,
        &RemoveInput {
            skill: "to_remove".to_owned(),
        },
    )
    .unwrap();

    assert_eq!(report.value.id.as_str(), "to_remove");
    assert_eq!(report.value.targets_removed, 1);
    assert!(!fs::exists(&root.join(".ivar/skills/to_remove")).unwrap());
    assert!(!fs::exists(&root.join(".claude/skills/to_remove")).unwrap());
}

#[test]
fn remove_also_tears_down_a_recorded_target_of_a_removed_provider() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "gone");
    let layout = Layout::at(root.clone());
    let manifest = crate::store::manifest::Manifest::read(&layout)
        .unwrap()
        .unwrap();
    let both = manifest
        .with_providers(crate::store::manifest::Providers::new(
            vec![
                crate::domain::provider::Provider::ClaudeCode,
                crate::domain::provider::Provider::Omp,
            ],
            crate::domain::provider::Provider::ClaudeCode,
        ))
        .unwrap();
    crate::store::manifest::Manifest::write(&layout, &both).unwrap();
    let ctx = Ctx::new(root.clone());
    legacy_root_link(&root, "gone", TargetId::Claude);
    legacy_root_link(&root, "gone", TargetId::Omp);
    crate::store::manifest::Manifest::write(&layout, &manifest).unwrap();

    let report = remove(
        &ctx,
        &RemoveInput {
            skill: "gone".to_owned(),
        },
    )
    .unwrap();

    assert_eq!(report.value.targets_removed, 2);
    assert!(!fs::exists(&root.join(".omp/skills/gone")).unwrap());
    assert!(!fs::exists(&root.join(".claude/skills/gone")).unwrap());
}

#[test]
fn remove_purges_the_lockfile_entry() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "locked");
    let ctx = Ctx::new(root.clone());

    // State as an earlier ivar left it.
    legacy_root_link(&root, "locked", TargetId::Claude);

    // Verify state exists.
    let state = skill::read(&root, crate::domain::skill::SkillRoot::Hall)
        .unwrap()
        .unwrap();
    assert_eq!(state.installations.len(), 1);

    remove(
        &ctx,
        &RemoveInput {
            skill: "locked".to_owned(),
        },
    )
    .unwrap();

    // Lockfile entry purged.
    let state = skill::read(&root, crate::domain::skill::SkillRoot::Hall).unwrap();
    assert!(
        state.is_none(),
        "lockfile should be absent after removing last skill"
    );
}

#[test]
fn remove_rejects_a_nonexistent_skill() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root);

    let failure = remove(
        &ctx,
        &RemoveInput {
            skill: "ghost".to_owned(),
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "skill.not_found");
    assert_eq!(failure.status, crate::error::Status::Blocked);
}

#[test]
fn remove_is_verifiable_by_state_cleanup() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "verify_me");
    let ctx = Ctx::new(root.clone());

    // Sync + remove.
    let _ = sync::sync(&ctx).unwrap();
    remove(
        &ctx,
        &RemoveInput {
            skill: "verify_me".to_owned(),
        },
    )
    .unwrap();

    // No state entries remain.
    let state = skill::read(&root, crate::domain::skill::SkillRoot::Hall).unwrap();
    assert!(state.is_none());

    // No skill directory remains.
    let skills_dir = root.join(".ivar").join("skills");
    let entries = fs::read_dir(&skills_dir).unwrap();
    assert!(entries.is_empty());
}

#[test]
fn remove_leaves_unrecorded_user_directory_alone() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "unsynced");
    let user_dir = root.join(".claude/skills/unsynced");
    fs::ensure_dir(&user_dir).unwrap();
    fs::write_text(&user_dir.join("user.txt"), "keep me").unwrap();

    let ctx = Ctx::new(root.clone());
    let report = remove(
        &ctx,
        &RemoveInput {
            skill: "unsynced".to_owned(),
        },
    )
    .unwrap();

    assert_eq!(report.value.targets_removed, 0);
    assert!(fs::exists(&user_dir).unwrap());
    assert!(fs::exists(&user_dir.join("user.txt")).unwrap());
    assert!(!fs::exists(&root.join(".ivar/skills/unsynced")).unwrap());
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
fn remove_unlinks_the_skill_from_an_open_session() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "skill-a");
    let (_view, skills) = open_session(&root, None);
    crate::action::skill::refresh_live_sessions(
        &crate::store::layout::Layout::at(root.clone()),
        &crate::store::manifest::Manifest::read(&crate::store::layout::Layout::at(root.clone()))
            .unwrap()
            .unwrap(),
    );
    assert!(link_exists(&skills.join("skill-a")));

    remove(
        &Ctx::new(root),
        &RemoveInput {
            skill: "skill-a".to_owned(),
        },
    )
    .unwrap();

    assert!(!link_exists(&skills.join("skill-a")));
}
