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
use crate::test_support::{legacy_root_link, link_exists, open_session, seeded_hall};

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

// -- skills.expose_at_root ----------------------------------------------------

fn expose_at_root(root: &camino::Utf8Path, on: bool) {
    let layout = Layout::at(root.to_path_buf());
    let mut raw: serde_json::Value =
        serde_json::from_str(&fs::read_text(&layout.manifest()).unwrap().unwrap()).unwrap();
    if on {
        raw["skills"] = serde_json::json!({ "expose_at_root": true });
    } else {
        raw.as_object_mut().unwrap().remove("skills");
    }
    fs::write_text(
        &layout.manifest(),
        &serde_json::to_string_pretty(&raw).unwrap(),
    )
    .unwrap();
}

fn git(root: &camino::Utf8Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@t")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@t")
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap()
}

fn symlink_target(path: &camino::Utf8Path) -> Option<camino::Utf8PathBuf> {
    match fs::read_symlink(path).unwrap() {
        fs::SymlinkTarget::Target(t) => Some(t),
        _ => None,
    }
}

#[test]
fn exposed_skills_are_linked_for_claude_and_codex_and_a_second_sync_is_a_no_op() {
    let (_guard, root) = seeded_hall();
    set_providers(&root, vec![Provider::ClaudeCode, Provider::Codex]);
    expose_at_root(&root, true);
    write_skill(&root, "audit", "Review a codebase");
    let local = root.join(".ivar/skills-local/mine");
    fs::ensure_dir(&local).unwrap();
    fs::write_text(
        &local.join("SKILL.md"),
        "---\nname: mine\ndescription: d\n---\n",
    )
    .unwrap();
    write_scoped_skill(&root, "scoped", "[api]");

    let first = sync(&Ctx::new(root.clone())).unwrap();

    assert_eq!(first.value.steps, 4);
    for dir in [".claude/skills", ".agents/skills"] {
        assert_eq!(
            symlink_target(&root.join(dir).join("audit")),
            Some(root.join(".ivar/skills/audit"))
        );
        assert_eq!(
            symlink_target(&root.join(dir).join("mine")),
            Some(root.join(".ivar/skills-local/mine"))
        );
        assert!(!fs::exists(&root.join(dir).join("scoped")).unwrap());
    }
    // A personal skill is recorded only in the personal state.
    let hall_state = skill::read(&root, SkillRoot::Hall).unwrap().unwrap();
    assert!(hall_state.installations.contains_key("audit"));
    assert!(!hall_state.installations.contains_key("mine"));
    let local_state = skill::read(&root, SkillRoot::Local).unwrap().unwrap();
    assert!(local_state.installations.contains_key("mine"));

    let second = sync(&Ctx::new(root.clone())).unwrap();
    assert_eq!(second.value.steps, 0);
    assert!(
        second
            .warnings
            .iter()
            .all(|w| w.code == "skill.unknown_repo"),
        "{:?}",
        second.warnings
    );
}

#[test]
fn turning_the_option_off_removes_only_the_links_ivar_recorded() {
    let (_guard, root) = seeded_hall();
    expose_at_root(&root, true);
    write_skill(&root, "audit", "Review a codebase");
    sync(&Ctx::new(root.clone())).unwrap();
    let mine = root.join(".claude/skills/mine");
    fs::ensure_dir(&mine).unwrap();
    fs::write_text(&mine.join("SKILL.md"), "mine\n").unwrap();
    assert!(fs::exists(&root.join(".claude/skills/audit")).unwrap());

    expose_at_root(&root, false);
    let off = sync(&Ctx::new(root.clone())).unwrap();

    assert_eq!(off.value.steps, 1);
    assert!(!fs::exists(&root.join(".claude/skills/audit")).unwrap());
    assert!(fs::exists(&mine.join("SKILL.md")).unwrap());
    assert!(skill::read(&root, SkillRoot::Hall).unwrap().is_none());
    assert_eq!(sync(&Ctx::new(root)).unwrap().value.steps, 0);
}

#[test]
fn a_relative_link_to_the_right_skill_is_adopted_not_rewritten() {
    let (_guard, root) = seeded_hall();
    expose_at_root(&root, true);
    write_skill(&root, "audit", "Review a codebase");
    let link = root.join(".claude/skills/audit");
    fs::ensure_dir(&root.join(".claude/skills")).unwrap();
    std::os::unix::fs::symlink("../../.ivar/skills/audit", link.as_std_path()).unwrap();

    let report = sync(&Ctx::new(root.clone())).unwrap();

    assert_eq!(report.value.steps, 0);
    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(
        symlink_target(&link),
        Some(camino::Utf8PathBuf::from("../../.ivar/skills/audit"))
    );
    let state = skill::read(&root, SkillRoot::Hall).unwrap().unwrap();
    assert!(
        state.installations["audit"]
            .providers
            .contains_key(&TargetId::Claude)
    );
    // The adopted link is then removed with the option, like one ivar made.
    expose_at_root(&root, false);
    assert_eq!(sync(&Ctx::new(root.clone())).unwrap().value.steps, 1);
    assert!(!fs::exists(&link).unwrap());
}

#[test]
fn a_path_ivar_did_not_create_is_a_conflict_and_is_left_alone() {
    let (_guard, root) = seeded_hall();
    set_providers(&root, vec![Provider::ClaudeCode, Provider::Codex]);
    expose_at_root(&root, true);
    write_skill(&root, "audit", "Review a codebase");
    write_skill(&root, "lint", "Check style");
    // A file, and a symlink to somewhere else.
    fs::ensure_dir(&root.join(".claude/skills/audit")).unwrap();
    fs::write_text(&root.join(".claude/skills/audit/SKILL.md"), "user's\n").unwrap();
    let elsewhere = root.join("elsewhere");
    fs::ensure_dir(&elsewhere).unwrap();
    fs::ensure_dir(&root.join(".agents/skills")).unwrap();
    std::os::unix::fs::symlink(
        elsewhere.as_std_path(),
        root.join(".agents/skills/lint").as_std_path(),
    )
    .unwrap();

    let report = sync(&Ctx::new(root.clone())).unwrap();

    let conflicts: Vec<_> = report
        .warnings
        .iter()
        .filter(|w| w.code == "skill.sync.root_conflict")
        .collect();
    assert_eq!(conflicts.len(), 2, "{:?}", report.warnings);
    assert_eq!(
        fs::read_text(&root.join(".claude/skills/audit/SKILL.md"))
            .unwrap()
            .unwrap(),
        "user's\n"
    );
    assert_eq!(
        symlink_target(&root.join(".agents/skills/lint")),
        Some(elsewhere)
    );
    // The other links were still made.
    assert!(symlink_target(&root.join(".claude/skills/lint")).is_some());
    assert!(symlink_target(&root.join(".agents/skills/audit")).is_some());
}

#[test]
fn disable_removes_the_link_and_enable_recreates_it() {
    let (_guard, root) = seeded_hall();
    expose_at_root(&root, true);
    write_skill(&root, "audit", "Review a codebase");
    sync(&Ctx::new(root.clone())).unwrap();
    let link = root.join(".claude/skills/audit");
    assert!(symlink_target(&link).is_some());
    let input = crate::action::skill::toggle::ToggleInput {
        skill: "audit".to_owned(),
    };

    crate::action::skill::toggle::disable(&Ctx::new(root.clone()), &input).unwrap();
    assert!(!fs::exists(&link).unwrap());
    crate::action::skill::toggle::enable(&Ctx::new(root.clone()), &input).unwrap();
    assert!(symlink_target(&link).is_some());
}

#[test]
fn links_are_excluded_locally_and_never_committed() {
    let (_guard, root) = seeded_hall();
    git(&root, &["init", "-q"]);
    expose_at_root(&root, true);
    write_skill(&root, "audit", "Review a codebase");
    let local = root.join(".ivar/skills-local/mine");
    fs::ensure_dir(&local).unwrap();
    fs::write_text(
        &local.join("SKILL.md"),
        "---\nname: mine\ndescription: d\n---\n",
    )
    .unwrap();

    sync(&Ctx::new(root.clone())).unwrap();

    let exclude = fs::read_text(&root.join(".git/info/exclude"))
        .unwrap()
        .unwrap();
    assert!(exclude.contains("/.claude/skills/audit"), "{exclude}");
    assert!(exclude.contains("/.claude/skills/mine"), "{exclude}");
    git(&root, &["add", "-A"]);
    let tracked = git(&root, &["ls-files"]);
    assert!(!tracked.contains(".claude/skills"), "{tracked}");
    assert!(tracked.contains(".ivar/skills/audit/SKILL.md"), "{tracked}");

    expose_at_root(&root, false);
    sync(&Ctx::new(root.clone())).unwrap();
    let exclude = fs::read_text(&root.join(".git/info/exclude"))
        .unwrap()
        .unwrap();
    assert!(!exclude.contains(".claude/skills"), "{exclude}");
}

#[test]
fn a_profile_that_filters_skills_warns_when_the_root_is_exposed() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let mut raw: serde_json::Value =
        serde_json::from_str(&fs::read_text(&layout.manifest()).unwrap().unwrap()).unwrap();
    raw["context"] =
        serde_json::json!({ "profiles": { "lean": { "skills": { "allow": ["a"] } } } });
    fs::write_text(
        &layout.manifest(),
        &serde_json::to_string_pretty(&raw).unwrap(),
    )
    .unwrap();

    let off = sync(&Ctx::new(root.clone())).unwrap();
    assert!(
        off.warnings
            .iter()
            .all(|w| w.code != "context.skill_filter_bypassed_at_root")
    );

    expose_at_root(&root, true);
    let on = sync(&Ctx::new(root)).unwrap();
    assert!(
        on.warnings
            .iter()
            .any(|w| w.code == "context.skill_filter_bypassed_at_root"),
        "{:?}",
        on.warnings
    );
}

#[test]
fn create_links_the_skill_at_the_root_and_remove_takes_the_links_away() {
    let (_guard, root) = seeded_hall();
    set_providers(&root, vec![Provider::ClaudeCode, Provider::Codex]);
    expose_at_root(&root, true);
    let ctx = Ctx::new(root.clone());

    let created = crate::action::skill::create::create(
        &ctx,
        crate::action::skill::create::CreateInput {
            id: "skill-a".to_owned(),
            description: "d".to_owned(),
            hall: true,
        },
    )
    .unwrap();
    assert!(created.value.at_root);
    assert!(symlink_target(&root.join(".claude/skills/skill-a")).is_some());
    assert!(symlink_target(&root.join(".agents/skills/skill-a")).is_some());

    crate::action::skill::remove::remove(
        &ctx,
        &crate::action::skill::remove::RemoveInput {
            skill: "skill-a".to_owned(),
        },
    )
    .unwrap();
    assert!(!fs::exists(&root.join(".claude/skills/skill-a")).unwrap());
    assert!(!fs::exists(&root.join(".agents/skills/skill-a")).unwrap());
}

#[rstest::rstest]
#[case::the_option_off(true)]
#[case::the_skill_disabled(false)]
fn an_ivar_named_hall_link_goes_in_one_sync_when_no_longer_wanted(#[case] option_off: bool) {
    let (_guard, root) = seeded_hall();
    expose_at_root(&root, true);
    write_skill(&root, "ivar-foo", "d");
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    let link = root.join(".claude/skills/ivar-foo");
    assert!(symlink_target(&link).is_some());

    if option_off {
        expose_at_root(&root, false);
    } else {
        // Recorded by hand: `skill disable` would reconcile by itself.
        fs::ensure_dir(&root.join(".ivar/skills-local")).unwrap();
        fs::write_text(
            &root.join(".ivar/skills-local/disabled.json"),
            "{\"disabled\":[\"ivar-foo\"]}\n",
        )
        .unwrap();
    }
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    assert!(!link_exists(&link));
    assert!(skill::read(&root, SkillRoot::Hall).unwrap().is_none());
}

#[test]
fn a_shipped_skill_wins_the_root_over_a_hall_skill_of_the_same_name() {
    let (_guard, root) = seeded_hall();
    expose_at_root(&root, true);
    let name = "ivar-execute-approved-plan";
    write_skill(&root, name, "mine");
    let source = root.join(".ivar/skills").join(name).join("SKILL.md");
    let mine = fs::read_text(&source).unwrap();
    let ctx = Ctx::new(root.clone());
    let conflicts = || {
        crate::action::sync::sync(&ctx, &Default::default())
            .unwrap()
            .warnings
            .iter()
            .filter(|w| w.code == "skill.sync.root_conflict")
            .count()
    };

    assert_eq!(conflicts(), 1);
    let state = fs::read_text(&root.join(".ivar/skills/state.json")).unwrap();
    assert_eq!(conflicts(), 1);

    assert_eq!(
        fs::read_text(&root.join(".ivar/skills/state.json")).unwrap(),
        state
    );
    assert_eq!(fs::read_text(&source).unwrap(), mine);
    let at_root = root.join(".claude/skills").join(name);
    assert!(fs::is_real_dir(&at_root).unwrap());
    assert_ne!(fs::read_text(&at_root.join("SKILL.md")).unwrap(), mine);
}
