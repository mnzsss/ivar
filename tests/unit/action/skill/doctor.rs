#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::action::skill::sync as skill_sync;
use crate::domain::finding::Severity;
use crate::domain::provider::Provider;
use crate::domain::skill_sync::TargetId;
use crate::store::layout::Layout;
use crate::store::manifest::{Manifest, Providers};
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

fn set_providers(root: &camino::Utf8Path, available: Vec<Provider>) {
    let layout = Layout::at(root.to_path_buf());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let updated = manifest
        .with_providers(Providers::new(available, Provider::ClaudeCode))
        .unwrap();
    Manifest::write(&layout, &updated).unwrap();
}

#[test]
fn doctor_reports_no_problems_in_a_fresh_synced_hall() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "healthy");
    let ctx = Ctx::new(root.clone());

    // Sync first to create targets.
    let _ = skill_sync::sync(&ctx).unwrap();

    let outcome = doctor(&ctx).unwrap();
    assert_eq!(outcome.value.count, 0);
    assert!(outcome.value.problems.is_empty());
}

#[test]
fn doctor_never_reports_targets_of_providers_the_hall_does_not_list() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "healthy");
    let ctx = Ctx::new(root.clone());
    let _ = skill_sync::sync(&ctx).unwrap();

    let outcome = doctor(&ctx).unwrap();

    assert!(
        outcome.value.problems.is_empty(),
        "{:?}",
        outcome
            .value
            .problems
            .iter()
            .map(|p| p.code)
            .collect::<Vec<_>>()
    );
}

#[test]
fn doctor_reports_a_root_link_an_earlier_ivar_left_for_a_hall_skill() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "kept");
    set_providers(&root, vec![Provider::ClaudeCode, Provider::OpenCode]);
    legacy_root_link(&root, "kept", TargetId::Claude);
    legacy_root_link(&root, "kept", TargetId::OpenCode);
    set_providers(&root, vec![Provider::ClaudeCode]);
    let ctx = Ctx::new(root.clone());

    let outcome = doctor(&ctx).unwrap();

    let subjects: Vec<_> = outcome
        .value
        .problems
        .iter()
        .filter(|p| p.code == "skill.root_link_stale")
        .map(|p| p.subject.as_str())
        .collect();
    assert_eq!(subjects, vec!["kept@claude", "kept@opencode"]);
    assert_eq!(
        outcome.value.problems[0].fix.command.as_deref(),
        Some("ivar skill sync")
    );

    skill_sync::sync(&ctx).unwrap();
    assert_eq!(doctor(&ctx).unwrap().value.count, 0);
}

#[test]
fn doctor_expects_no_hall_skill_at_the_hall_root() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "broken");
    let ctx = Ctx::new(root.clone());
    let _ = skill_sync::sync(&ctx).unwrap();

    let outcome = doctor(&ctx).unwrap();

    assert_eq!(outcome.value.count, 0, "{:?}", outcome.value.problems);
}

#[test]
fn doctor_handles_an_empty_hall() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root);

    let outcome = doctor(&ctx).unwrap();
    assert_eq!(outcome.value.count, 0);
}

#[test]
fn the_human_surface_reports_problems_with_fixes() {
    let outcome = DoctorOutcome {
        global: None,
        root: Utf8PathBuf::from("/hall"),
        count: 1,
        problems: vec![
            Finding::new(
                "skill.target_missing",
                "audit@claude",
                "materialised target for `audit` at `/target` is missing",
                "Run `ivy skill sync` to repair.",
            )
            .with_command("ivy skill sync"),
        ],
    };

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();

    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("1 problem found:"));
    assert!(text.contains("skill.target_missing"));
    assert!(text.contains("fix: Run `ivy skill sync` to repair."));
}

#[test]
fn the_human_surface_reports_clean_state() {
    let outcome = DoctorOutcome {
        global: None,
        root: Utf8PathBuf::from("/hall"),
        count: 0,
        problems: Vec::new(),
    };

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();

    assert_eq!(String::from_utf8(out).unwrap(), "No problems found.\n");
}

fn hall_with_repo_skill(repo_skill: &str) -> (tempfile::TempDir, camino::Utf8PathBuf) {
    use crate::domain::name::{BranchName, HallName, RepoName};
    use crate::domain::provider::Provider;
    use crate::store::manifest::{Manifest, Providers, Repo};

    let (guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![Repo::new(
            RepoName::new("api").unwrap(),
            root.join("origin-api").as_str(),
            BranchName::new("main").unwrap(),
        )],
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    let dir = layout
        .repo_worktree(
            &RepoName::new("api").unwrap(),
            &BranchName::new("main").unwrap(),
        )
        .join(".claude/skills")
        .join(repo_skill);
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        &format!("---\nname: {repo_skill}\n---\n"),
    )
    .unwrap();
    (guard, root)
}

#[test]
fn repo_skill_problems_reports_a_repo_skill_shadowed_by_a_hall_skill() {
    let (_guard, root) = hall_with_repo_skill("commit");
    write_skill(&root, "commit");
    let layout = Layout::at(root.clone());

    let problems = repo_skill_problems(&layout, None);

    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].code, "skill.repo_prefixed");
    assert_eq!(problems[0].subject, "api/.claude/skills/commit");
    assert_eq!(problems[0].severity, Severity::Info);
    assert!(
        problems[0].fix.action.contains("optional"),
        "{}",
        problems[0].fix.action
    );
    assert!(
        problems[0].message.contains("api--commit"),
        "{}",
        problems[0].message
    );
}

#[test]
fn repo_skill_problems_reports_an_unreachable_repo_skill_as_an_error() {
    let (_guard, root) = hall_with_repo_skill("commit");
    write_skill(&root, "commit");
    write_skill(&root, "api--commit");
    let layout = Layout::at(root.clone());

    let problems = repo_skill_problems(&layout, None);

    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].code, "skill.repo_skipped");
    assert_eq!(problems[0].severity, Severity::Error);
    assert!(
        problems[0].fix.action.contains("Rename"),
        "{}",
        problems[0].fix.action
    );
}

#[test]
fn repo_skill_problems_is_empty_when_names_are_unique() {
    let (_guard, root) = hall_with_repo_skill("react-doctor");

    assert!(repo_skill_problems(&Layout::at(root), None).is_empty());
}

#[test]
fn doctor_reports_no_problem_for_a_synced_external_skill() {
    let (_guard, root) = seeded_hall();
    let dir = Layout::at(root.to_path_buf()).hall_skills().join("ext");
    fs::ensure_dir(&dir).unwrap();
    let content = "---\nname: ext\nsource:\n  repo: owner/repo\n  path: skills/ext\n  ref: main\n---\n\nBody.\n";
    fs::write_text(&dir.join("SKILL.md"), content).unwrap();
    let ctx = Ctx::new(root.clone());

    let r1 = skill_sync::sync(&ctx).unwrap();
    assert!(r1.is_clean());
    assert_eq!(r1.value.steps, 0);

    let outcome = doctor(&ctx).unwrap();
    assert!(
        !outcome
            .value
            .problems
            .iter()
            .any(|p| p.code == "skill.not_a_symlink"),
        "doctor must not report skill.not_a_symlink for copied external skills, but got: {:?}",
        outcome.value.problems
    );
    assert_eq!(outcome.value.count, 0);
}

#[test]
fn a_disabled_skill_is_not_a_missing_target() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "lint");
    let mut disabled = crate::store::skill::DisabledSkills::default();
    disabled.disabled.insert("lint".to_owned());
    crate::store::skill::write_disabled(&root, &disabled).unwrap();
    skill_sync::sync(&Ctx::new(root.clone())).unwrap();

    let problems = doctor(&Ctx::new(root)).unwrap().value.problems;

    assert!(
        problems.iter().all(|p| p.code != "skill.target_missing"),
        "{problems:?}"
    );
}

fn write_scoped_skill(root: &camino::Utf8Path, id: &str, repos: &str) {
    let dir = crate::store::layout::Layout::at(root.to_path_buf())
        .hall_skills()
        .join(id);
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        &format!("---\nname: {id}\ndescription: d\nrepos: {repos}\n---\n\nBody.\n"),
    )
    .unwrap();
}

#[test]
fn a_skill_with_repos_is_not_a_missing_target() {
    let (_guard, root) = seeded_hall();
    write_scoped_skill(&root, "audit", "[api]");

    let problems = doctor(&Ctx::new(root)).unwrap().value.problems;

    assert!(
        problems.iter().all(|p| p.code != "skill.target_missing"),
        "{problems:?}"
    );
}

#[test]
fn repos_naming_an_unknown_repo_is_a_problem() {
    let (_guard, root) = seeded_hall();
    write_scoped_skill(&root, "audit", "[ghost]");

    let problems = doctor(&Ctx::new(root)).unwrap().value.problems;

    assert!(
        problems.iter().any(|p| p.code == "skill.unknown_repo"),
        "{problems:?}"
    );
}

#[test]
fn doctor_reports_a_root_copy_an_earlier_ivar_left_and_sync_clears_it() {
    let (_guard, root) = seeded_hall();
    let copy = root.join(".claude/skills/ghost");
    fs::ensure_dir(&copy).unwrap();
    fs::write_text(&copy.join("SKILL.md"), "copied\n").unwrap();
    let mut state = crate::domain::skill_sync::State::default();
    state.installations.insert(
        "ghost".to_owned(),
        crate::domain::skill_sync::InstallationEntry {
            source_path: root.join(".ivar/skills/ghost"),
            source_hash: "mtime:1".to_owned(),
            installed_at: "1Z".to_owned(),
            commit_sha: None,
            providers: [(
                TargetId::Claude,
                crate::domain::skill_sync::ProviderEntry {
                    target_path: camino::Utf8PathBuf::from(".claude/skills/ghost"),
                    rendered_hash: "mtime:1".to_owned(),
                    linked_at: "1Z".to_owned(),
                    mode: Some(crate::domain::skill::RenderMode::Copy),
                },
            )]
            .into_iter()
            .collect(),
        },
    );
    crate::store::skill::write(&root, crate::domain::skill::SkillRoot::Hall, &state).unwrap();
    let ctx = Ctx::new(root.clone());

    let outcome = doctor(&ctx).unwrap();

    assert!(
        outcome
            .value
            .problems
            .iter()
            .any(|p| p.code == "skill.root_link_stale" && p.subject == "ghost@claude")
    );

    skill_sync::sync(&ctx).unwrap();
    assert_eq!(doctor(&ctx).unwrap().value.count, 0);
}

#[test]
fn doctor_reports_a_hand_made_root_link_but_not_foreign_ones() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "x");
    fs::ensure_dir(&root.join(".claude/skills")).unwrap();
    std::os::unix::fs::symlink(root.join(".ivar/skills/x"), root.join(".claude/skills/x")).unwrap();
    let elsewhere = root.join("elsewhere");
    fs::ensure_dir(&elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join(".claude/skills/y")).unwrap();

    let outcome = doctor(&Ctx::new(root)).unwrap();

    let codes: Vec<_> = outcome.value.problems.iter().map(|p| p.code).collect();
    assert_eq!(
        codes,
        vec!["skill.root_link_unmanaged"],
        "{:?}",
        outcome.value.problems
    );
    assert!(
        outcome.value.problems[0]
            .subject
            .ends_with(".claude/skills/x")
    );
}

fn expose_at_root(root: &camino::Utf8Path) {
    let layout = Layout::at(root.to_path_buf());
    let mut raw: serde_json::Value =
        serde_json::from_str(&fs::read_text(&layout.manifest()).unwrap().unwrap()).unwrap();
    raw["skills"] = serde_json::json!({ "expose_at_root": true });
    fs::write_text(
        &layout.manifest(),
        &serde_json::to_string_pretty(&raw).unwrap(),
    )
    .unwrap();
}

fn codes(root: &camino::Utf8Path) -> Vec<String> {
    doctor(&Ctx::new(root.to_path_buf()))
        .unwrap()
        .value
        .problems
        .into_iter()
        .map(|p| p.code.to_owned())
        .collect()
}

#[test]
fn doctor_does_not_report_managed_root_links_while_the_option_is_on() {
    let (_guard, root) = seeded_hall();
    expose_at_root(&root);
    write_skill(&root, "audit");
    skill_sync::sync(&Ctx::new(root.clone())).unwrap();
    // A hand-made relative link that sync would adopt.
    write_skill(&root, "lint");
    std::os::unix::fs::symlink(
        "../../.ivar/skills/lint",
        root.join(".claude/skills/lint").as_std_path(),
    )
    .unwrap();

    assert!(codes(&root).is_empty(), "{:?}", codes(&root));
}

#[test]
fn doctor_reports_a_missing_root_link_with_the_sync_fix() {
    let (_guard, root) = seeded_hall();
    expose_at_root(&root);
    write_skill(&root, "audit");
    skill_sync::sync(&Ctx::new(root.clone())).unwrap();
    fs::remove_path(&root.join(".claude/skills/audit")).unwrap();

    let report = doctor(&Ctx::new(root.clone())).unwrap();

    let missing: Vec<_> = report
        .value
        .problems
        .iter()
        .filter(|p| p.code == "skill.root_link_missing")
        .collect();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].fix.command.as_deref(), Some("ivar skill sync"));
    assert!(!codes(&root).iter().any(|c| c == "skill.root_link_stale"));
}

#[test]
fn doctor_still_reports_the_link_of_a_disabled_skill_as_stale() {
    let (_guard, root) = seeded_hall();
    expose_at_root(&root);
    write_skill(&root, "audit");
    skill_sync::sync(&Ctx::new(root.clone())).unwrap();
    let mut disabled = skill::read_disabled(&root).unwrap();
    disabled.disabled.insert("audit".to_owned());
    skill::write_disabled(&root, &disabled).unwrap();

    assert_eq!(codes(&root), vec!["skill.root_link_stale"]);
}

#[test]
fn doctor_reports_every_directory_no_command_can_read_as_a_skill() {
    let (_guard, root) = seeded_hall();
    write_skill(&root, "healthy");
    let layout = Layout::at(root.clone());
    for (dir, text) in [
        (
            layout.hall_skills().join("broken-yaml"),
            Some("---\ndescription: Use when: x\n---\n"),
        ),
        (layout.hall_skills().join("no-file"), None),
        (
            layout.hall_skills_local().join("no-header"),
            Some("just text\n"),
        ),
        (
            layout.hall_skills_local().join("no-name"),
            Some("---\ndescription: d\n---\n"),
        ),
        (layout.hall_skills_local().join(".archive"), None),
    ] {
        fs::ensure_dir(&dir).unwrap();
        if let Some(text) = text {
            fs::write_text(&dir.join("SKILL.md"), text).unwrap();
        }
    }

    let problems = doctor(&Ctx::new(root)).unwrap().value.problems;

    let found: Vec<(&str, &str)> = problems
        .iter()
        .map(|p| (p.code, p.subject.as_str()))
        .collect();
    assert_eq!(
        found,
        [
            ("skill.unreadable", "broken-yaml"),
            ("skill.unreadable", "no-file"),
            ("skill.unreadable", "no-header"),
            ("skill.unreadable", "no-name"),
        ]
    );
}

#[test]
fn a_link_loop_is_reported_with_its_reason_and_does_not_stop_the_doctor() {
    let (_guard, root) = seeded_hall();
    let skills = Layout::at(root.clone()).hall_skills();
    fs::ensure_dir(&skills).unwrap();
    fs::create_symlink(Utf8Path::new("round"), &skills.join("round")).unwrap();

    let problems = doctor(&Ctx::new(root)).unwrap().value.problems;

    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!(problems[0].code, "skill.unreadable");
    assert_eq!(problems[0].subject, "round");
    assert!(
        problems[0].message.contains("symbolic links"),
        "{}",
        problems[0].message
    );
}
