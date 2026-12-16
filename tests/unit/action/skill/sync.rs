#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::domain::provider::Provider;
use crate::domain::skill::SkillRoot;
use crate::domain::skill_sync::{InstallationEntry, ProviderEntry, State, TargetId};
use crate::store::layout::Layout;
use crate::store::manifest::{Manifest, Providers};
use crate::test_support::{legacy_root_link, seeded_hall};

fn write_skill(root: &camino::Utf8Path, id: &str, description: &str) {
    let dir = Layout::at(root.to_path_buf()).hall_skills().join(id);
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        &format!("---\nname: {id}\ndescription: {description}\n---\n\nBody.\n"),
    )
    .unwrap();
}

fn set_providers(root: &camino::Utf8Path, available: Vec<Provider>) {
    let layout = Layout::at(root.to_path_buf());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let updated = manifest
        .with_providers(Providers::new(available.clone(), available[0]))
        .unwrap();
    Manifest::write(&layout, &updated).unwrap();
}

#[test]
fn sync_links_no_hall_skill_at_the_hall_root() {
    let (_guard, root) = seeded_hall(); // providers: [claude-code]
    write_skill(&root, "audit", "Review a codebase");

    let report = sync(&Ctx::new(root.clone())).unwrap();

    assert!(report.is_clean());
    assert_eq!(report.value.steps, 0);
    assert!(!fs::exists(&root.join(".claude/skills/audit")).unwrap());
    assert!(!fs::exists(&root.join(".agents/skills/audit")).unwrap());
    assert!(!fs::exists(&root.join(".opencode")).unwrap());
    assert!(!fs::exists(&root.join(".omp/skills")).unwrap());
    assert!(skill::read(&root, SkillRoot::Hall).unwrap().is_none());
}

#[test]
fn sync_removes_only_the_root_links_ivar_created_and_is_then_a_no_op() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "audit", "Review a codebase");
    write_skill(&root, "lint", "Check code style");
    legacy_root_link(&root, "audit", TargetId::Claude);
    // Not created by ivar: no state entry, so it stays.
    let mine = root.join(".claude/skills/mine");
    fs::ensure_dir(&mine).unwrap();
    fs::write_text(&mine.join("SKILL.md"), "mine\n").unwrap();
    // A hall skill's name taken by the user's own directory: a recorded
    // path that is no longer ivar's link is the user's now.
    legacy_root_link(&root, "lint", TargetId::Claude);
    fs::remove_path(&root.join(".claude/skills/lint")).unwrap();
    fs::ensure_dir(&root.join(".claude/skills/lint")).unwrap();
    fs::write_text(&root.join(".claude/skills/lint/SKILL.md"), "user's lint\n").unwrap();

    let first = sync(&Ctx::new(root.clone())).unwrap();

    assert!(first.is_clean());
    assert_eq!(first.value.steps, 1);
    assert!(!fs::exists(&root.join(".claude/skills/audit")).unwrap());
    assert!(fs::exists(&mine.join("SKILL.md")).unwrap());
    assert_eq!(
        fs::read_text(&root.join(".claude/skills/lint/SKILL.md"))
            .unwrap()
            .unwrap(),
        "user's lint\n"
    );
    assert!(skill::read(&root, SkillRoot::Hall).unwrap().is_none());

    let second = sync(&Ctx::new(root.clone())).unwrap();
    assert!(second.is_clean());
    assert_eq!(second.value.steps, 0);
    assert!(fs::exists(&root.join(".claude/skills/lint/SKILL.md")).unwrap());
}

#[test]
fn a_deleted_config_dir_of_a_removed_provider_is_not_recreated() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "audit", "Review a codebase");
    set_providers(&root, vec![Provider::ClaudeCode, Provider::OpenCode]);
    legacy_root_link(&root, "audit", TargetId::OpenCode);
    sync(&Ctx::new(root.clone())).unwrap();
    assert!(!fs::exists(&root.join(".opencode/skills/audit")).unwrap());

    set_providers(&root, vec![Provider::ClaudeCode]);
    fs::remove_path(&root.join(".opencode")).unwrap();
    sync(&Ctx::new(root.clone())).unwrap();

    assert!(!fs::exists(&root.join(".opencode")).unwrap());
}

#[test]
fn sync_removes_targets_of_a_provider_dropped_from_the_manifest() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "audit", "Review a codebase");
    set_providers(&root, vec![Provider::ClaudeCode, Provider::OpenCode]);
    legacy_root_link(&root, "audit", TargetId::Claude);
    legacy_root_link(&root, "audit", TargetId::OpenCode);
    // A file ivar never recorded, and a hall-owned sibling of skills/.
    fs::ensure_dir(&root.join(".opencode/skills/mine")).unwrap();
    fs::write_text(&root.join(".opencode/package.json"), "{}\n").unwrap();

    set_providers(&root, vec![Provider::ClaudeCode]); // hand edit, no `provider remove`
    let report = sync(&Ctx::new(root.clone())).unwrap();

    assert!(report.is_clean());
    assert_eq!(report.value.steps, 2);
    assert!(!fs::exists(&root.join(".opencode/skills/audit")).unwrap());
    assert!(fs::exists(&root.join(".opencode/skills/mine")).unwrap());
    assert!(fs::exists(&root.join(".opencode/package.json")).unwrap());
    assert!(!fs::exists(&root.join(".claude/skills/audit")).unwrap());
    assert!(skill::read(&root, SkillRoot::Hall).unwrap().is_none());
}

#[test]
fn an_emptied_skills_dir_of_a_removed_provider_is_removed_but_not_its_config_dir() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "audit", "Review a codebase");
    set_providers(&root, vec![Provider::ClaudeCode, Provider::OpenCode]);
    legacy_root_link(&root, "audit", TargetId::OpenCode);
    fs::write_text(&root.join(".opencode/package.json"), "{}\n").unwrap();

    set_providers(&root, vec![Provider::ClaudeCode]);
    sync(&Ctx::new(root.clone())).unwrap();

    assert!(!fs::exists(&root.join(".opencode/skills")).unwrap());
    assert!(fs::exists(&root.join(".opencode/package.json")).unwrap());
}

#[test]
fn a_recorded_copy_with_a_hall_relative_path_is_removed_under_the_hall_root() {
    // State as 0.16 wrote it: hall-relative `target_path`, copy mode,
    // provider no longer available. The test process cwd is not the hall.
    let (_guard, root) = seeded_hall();
    let copy = root.join(".omp/skills/ghost");
    fs::ensure_dir(&copy).unwrap();
    fs::write_text(&copy.join("SKILL.md"), "copied\n").unwrap();
    let mut installations = std::collections::HashMap::new();
    installations.insert(
        "ghost".to_owned(),
        InstallationEntry {
            source_path: root.join(".ivar/skills-local/ghost"),
            source_hash: "mtime:1".to_owned(),
            installed_at: "1Z".to_owned(),
            commit_sha: None,
            providers: [(
                TargetId::Omp,
                ProviderEntry {
                    target_path: camino::Utf8PathBuf::from(".omp/skills/ghost"),
                    rendered_hash: "mtime:1".to_owned(),
                    linked_at: "1Z".to_owned(),
                    mode: Some(crate::domain::skill::RenderMode::Copy),
                },
            )]
            .into_iter()
            .collect(),
        },
    );
    skill::write(&root, SkillRoot::Local, &State { installations }).unwrap();

    let report = sync(&Ctx::new(root.clone())).unwrap();

    assert!(report.is_clean());
    assert_eq!(report.value.steps, 1);
    assert!(!fs::exists(&copy).unwrap());
    assert!(skill::read(&root, SkillRoot::Local).unwrap().is_none());
}

#[cfg(unix)]
#[test]
fn a_failed_orphan_removal_keeps_its_provider_record() {
    let (_guard, root) = seeded_hall();
    let skills_dir = root.join(".omp/skills");
    let orphan = skills_dir.join("ghost");
    fs::ensure_dir(&orphan).unwrap();
    fs::write_text(&orphan.join("SKILL.md"), "copied\n").unwrap();
    let original_mode = fs::unix_mode(&skills_dir).unwrap().unwrap();

    let state = State {
        installations: [(
            "ghost".to_owned(),
            InstallationEntry {
                source_path: root.join(".ivar/skills-local/ghost"),
                source_hash: "mtime:1".to_owned(),
                installed_at: "1Z".to_owned(),
                commit_sha: None,
                providers: [(
                    TargetId::Omp,
                    ProviderEntry {
                        target_path: camino::Utf8PathBuf::from(".omp/skills/ghost"),
                        rendered_hash: "mtime:1".to_owned(),
                        linked_at: "1Z".to_owned(),
                        mode: Some(crate::domain::skill::RenderMode::Copy),
                    },
                )]
                .into_iter()
                .collect(),
            },
        )]
        .into_iter()
        .collect(),
    };
    skill::write(&root, SkillRoot::Local, &state).unwrap();
    fs::chmod(&skills_dir, 0o555).unwrap();

    let report = sync(&Ctx::new(root.clone()));
    fs::chmod(&skills_dir, original_mode).unwrap();
    let report = report.unwrap();

    assert!(!report.warnings.is_empty());
    assert_eq!(report.value.steps, 0);
    assert!(fs::is_dir(&orphan).unwrap());
    let persisted = skill::read(&root, SkillRoot::Local).unwrap().unwrap();
    assert!(
        persisted.installations["ghost"]
            .providers
            .contains_key(&TargetId::Omp)
    );
}

#[test]
fn cleanup_is_idempotent() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "audit", "Review a codebase");
    set_providers(&root, vec![Provider::ClaudeCode, Provider::OpenCode]);
    legacy_root_link(&root, "audit", TargetId::OpenCode);
    sync(&Ctx::new(root.clone())).unwrap();
    set_providers(&root, vec![Provider::ClaudeCode]);
    sync(&Ctx::new(root.clone())).unwrap();

    let again = sync(&Ctx::new(root.clone())).unwrap();

    assert!(again.is_clean());
    assert_eq!(again.value.steps, 0);
}

#[test]
fn running_sync_twice_changes_nothing() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "refactor", "Restructure code");
    legacy_root_link(&root, "refactor", TargetId::Claude);
    let ctx = Ctx::new(root.clone());

    // First run: migrates the root link away.
    let r1 = sync(&ctx).unwrap();
    assert_eq!(r1.value.steps, 1);

    // Second run: nothing left to do.
    let r2 = sync(&ctx).unwrap();
    assert!(r2.is_clean());
    assert_eq!(r2.value.steps, 0);
}

#[test]
fn sync_handles_an_empty_hall() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());

    let report = sync(&ctx).unwrap();
    assert!(report.is_clean());
    assert_eq!(report.value.steps, 0);
}

#[test]
fn sync_leaves_no_state_for_hall_skills() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "persist", "Should not be rooted");
    let ctx = Ctx::new(root.clone());

    sync(&ctx).unwrap();

    assert!(skill::read(&root, SkillRoot::Hall).unwrap().is_none());
}

#[test]
fn sync_makes_no_root_copy_of_an_external_skill() {
    let (_guard, root) = seeded_hall();
    let dir = Layout::at(root.to_path_buf()).hall_skills().join("ext");
    fs::ensure_dir(&dir).unwrap();
    let content = "---\nname: ext\nsource:\n  repo: owner/repo\n  path: skills/ext\n  ref: main\n---\n\nBody.\n";
    fs::write_text(&dir.join("SKILL.md"), content).unwrap();
    let ctx = Ctx::new(root.clone());

    let r1 = sync(&ctx).unwrap();
    assert!(r1.is_clean());
    assert_eq!(r1.value.steps, 0);
    assert!(!fs::exists(&root.join(".claude/skills/ext")).unwrap());

    let r2 = sync(&ctx).unwrap();
    assert!(r2.is_clean());
    assert_eq!(r2.value.steps, 0);
}

#[test]
fn reconcile_adds_nothing_for_a_disabled_or_an_enabled_skill() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "audit", "Review a codebase");
    write_skill(&root, "refactor", "Restructure code");
    let mut disabled = crate::store::skill::DisabledSkills::default();
    disabled.disabled.insert("audit".to_owned());
    crate::store::skill::write_disabled(&root, &disabled).unwrap();

    sync(&Ctx::new(root.clone())).unwrap();

    assert!(!fs::exists(&root.join(".claude/skills/audit")).unwrap());
    assert!(!fs::exists(&root.join(".claude/skills/refactor")).unwrap());
}

fn provider_entries(root: &camino::Utf8Path) -> Vec<crate::action::sync::Entry> {
    let layout = Layout::at(root.to_path_buf());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    crate::action::sync::sync_providers(&layout, &manifest, &mut entries, &mut warnings);
    assert!(warnings.is_empty(), "{warnings:?}");
    entries
}

#[test]
fn a_removed_provider_with_nothing_on_disk_reports_no_lines() {
    let (_guard, root) = seeded_hall();
    set_providers(
        &root,
        vec![Provider::ClaudeCode, Provider::Codex, Provider::T3],
    );

    let entries = provider_entries(&root);

    assert!(!entries.is_empty());
    assert!(
        entries
            .iter()
            .all(|e| e.surface != "opencode" && e.surface != "omp"),
        "{entries:?}"
    );
}

#[test]
fn a_dropped_provider_reports_removed_files_and_its_empty_config_dir() {
    let (_guard, root) = seeded_hall();
    set_providers(&root, vec![Provider::ClaudeCode, Provider::Omp]);
    provider_entries(&root);
    fs::ensure_dir(&root.join(".omp/hooks/pre")).unwrap();
    fs::ensure_dir(&root.join(".omp/extensions")).unwrap();
    assert!(fs::exists(&root.join(".omp")).unwrap());

    set_providers(&root, vec![Provider::ClaudeCode]);
    let entries = provider_entries(&root);

    let omp: Vec<_> = entries.iter().filter(|e| e.surface == "omp").collect();
    assert!(!omp.is_empty());
    assert!(
        omp.iter()
            .all(|e| e.change == crate::action::sync::Change::Removed),
        "{omp:?}"
    );
    assert!(
        omp.iter()
            .any(|e| e.label.contains(".omp/hooks/pre/ivar.js"))
    );
    assert!(omp.iter().any(|e| e.label == ".omp config dir"));
    assert!(!fs::exists(&root.join(".omp")).unwrap());
}

#[test]
fn a_non_empty_config_dir_of_a_removed_provider_is_kept_without_a_line() {
    let (_guard, root) = seeded_hall();
    fs::ensure_dir(&root.join(".opencode")).unwrap();
    fs::write_text(&root.join(".opencode/package.json"), "{}\n").unwrap();

    let entries = provider_entries(&root);

    assert!(entries.iter().all(|e| e.surface != "opencode"));
    assert!(fs::exists(&root.join(".opencode/package.json")).unwrap());
}

#[test]
fn the_shared_claude_dir_is_never_pruned_while_a_listed_provider_uses_it() {
    let (_guard, root) = seeded_hall();
    set_providers(&root, vec![Provider::ClaudeCode]);
    fs::ensure_dir(&root.join(".claude/empty")).unwrap();

    provider_entries(&root);

    assert!(fs::exists(&root.join(".claude/empty")).unwrap());
}

#[test]
fn two_removed_providers_sharing_a_config_dir_report_it_once() {
    let (_guard, root) = seeded_hall();
    set_providers(&root, vec![Provider::Codex]);
    fs::ensure_dir(&root.join(".claude/empty")).unwrap();

    let entries = provider_entries(&root);

    let lines = entries
        .iter()
        .filter(|e| e.label == ".claude config dir")
        .count();
    assert_eq!(lines, 1, "{entries:?}");
    assert!(!fs::exists(&root.join(".claude")).unwrap());
}

#[test]
fn an_unprunable_config_dir_becomes_a_failed_line_and_a_warning() {
    use std::os::unix::fs::PermissionsExt;

    let (_guard, root) = seeded_hall();
    set_providers(&root, vec![Provider::ClaudeCode]);
    let locked = root.join(".omp/locked");
    fs::ensure_dir(&locked).unwrap();
    std::fs::set_permissions(locked.as_std_path(), std::fs::Permissions::from_mode(0o000)).unwrap();
    let restore = || {
        std::fs::set_permissions(locked.as_std_path(), std::fs::Permissions::from_mode(0o755))
            .unwrap();
    };
    if std::fs::read_dir(locked.as_std_path()).is_ok() {
        // Permission bits are not enforced (running as root): no way to fail.
        restore();
        return;
    }

    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    crate::action::sync::sync_providers(&layout, &manifest, &mut entries, &mut warnings);
    restore();

    assert!(
        entries.iter().any(|e| e.surface == "omp"
            && e.label == ".omp config dir"
            && e.change == crate::action::sync::Change::Failed),
        "{entries:?}"
    );
    assert!(!warnings.is_empty());
    assert!(fs::exists(&root.join(".omp")).unwrap());
}

fn write_scoped_skill(root: &camino::Utf8Path, id: &str, repos: &str) {
    let dir = Layout::at(root.to_path_buf()).hall_skills().join(id);
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        &format!("---\nname: {id}\ndescription: d\nrepos: {repos}\n---\n\nBody.\n"),
    )
    .unwrap();
}

#[test]
fn a_skill_with_repos_gets_no_root_target_and_loses_an_existing_one() {
    let (_guard, root) = seeded_hall();
    write_scoped_skill(&root, "audit", "[api]");
    legacy_root_link(&root, "audit", TargetId::Claude);
    assert!(fs::exists(&root.join(".claude/skills/audit")).unwrap());

    sync(&Ctx::new(root.clone())).unwrap();

    assert!(!fs::exists(&root.join(".claude/skills/audit")).unwrap());
}

#[test]
fn repos_naming_an_unknown_repo_warns_without_failing() {
    let (_guard, root) = seeded_hall();
    write_scoped_skill(&root, "audit", "[ghost]");
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let mut warnings = Vec::new();

    reconcile(&layout, &manifest, &mut warnings).unwrap();

    assert!(
        warnings.iter().any(|w| w.code == "skill.unknown_repo"),
        "{warnings:?}"
    );
}

#[test]
fn a_recorded_root_copy_of_an_available_provider_is_removed_and_forgotten() {
    let (_guard, root) = seeded_hall();
    let copy = root.join(".claude/skills/ghost");
    fs::ensure_dir(&copy).unwrap();
    fs::write_text(&copy.join("SKILL.md"), "copied\n").unwrap();
    record_root_copy(&root, "ghost", &copy);

    let report = sync(&Ctx::new(root.clone())).unwrap();

    assert!(report.is_clean());
    assert_eq!(report.value.steps, 1);
    assert!(!fs::exists(&copy).unwrap());
    assert!(skill::read(&root, SkillRoot::Hall).unwrap().is_none());
}

#[test]
fn a_recorded_copy_the_user_replaced_with_a_link_is_kept_and_forgotten() {
    let (_guard, root) = seeded_hall();
    let elsewhere = root.join("elsewhere");
    fs::ensure_dir(&elsewhere).unwrap();
    let path = root.join(".claude/skills/ghost");
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::replace_symlink_if_changed(&elsewhere, &path).unwrap();
    record_root_copy(&root, "ghost", &path);

    sync(&Ctx::new(root.clone())).unwrap();

    assert!(fs::exists(&elsewhere).unwrap());
    assert!(fs::read_symlink(&path).is_ok_and(|t| matches!(t, fs::SymlinkTarget::Target(_))));
    assert!(skill::read(&root, SkillRoot::Hall).unwrap().is_none());
}

fn record_root_copy(root: &camino::Utf8Path, id: &str, path: &camino::Utf8Path) {
    let mut installations = std::collections::HashMap::new();
    installations.insert(
        id.to_owned(),
        InstallationEntry {
            source_path: root.join(".ivar/skills").join(id),
            source_hash: "mtime:1".to_owned(),
            installed_at: "1Z".to_owned(),
            commit_sha: None,
            providers: [(
                TargetId::Claude,
                ProviderEntry {
                    target_path: path.strip_prefix(root).unwrap().to_path_buf(),
                    rendered_hash: "mtime:1".to_owned(),
                    linked_at: "1Z".to_owned(),
                    mode: Some(crate::domain::skill::RenderMode::Copy),
                },
            )]
            .into_iter()
            .collect(),
        },
    );
    skill::write(root, SkillRoot::Hall, &State { installations }).unwrap();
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
fn sync_refreshes_open_sessions() {
    let (_guard, root) = seeded_hall();
    let (_view, skills) = open_session(&root, None);
    let dir = root.join(".ivar/skills/skill-a");
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        "---\nname: skill-a\ndescription: d\n---\n",
    )
    .unwrap();
    assert!(!link_exists(&skills.join("skill-a")));

    sync(&Ctx::new(root)).unwrap();

    assert!(link_exists(&skills.join("skill-a")));
}
