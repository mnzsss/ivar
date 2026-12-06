#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

//! The repo skills and hall settings a view links.

use super::*;

#[test]
fn materialise_links_repo_skills_for_every_provider() {
    let (_guard, root) = hall_with_promoted_feature();
    let worktree = Layout::at(root.clone()).repo_worktree(
        &RepoName::new("api").unwrap(),
        &BranchName::new("checkout").unwrap(),
    );
    write_repo_skill(
        &worktree.join(".claude/skills/ivar-probe-api-skill"),
        "ivar-probe-api-skill",
    );

    for provider in Provider::ALL {
        let view_dir = checkout_view(&root, provider);
        let link = view_dir
            .join(provider.skills_dir())
            .join("ivar-probe-api-skill");
        match fs::read_symlink(&link).unwrap() {
            fs::SymlinkTarget::Target(t) => {
                assert_eq!(
                    t, "../../api/.claude/skills/ivar-probe-api-skill",
                    "{provider:?}"
                )
            }
            other => panic!("{provider:?}: expected a symlink, got {other:?}"),
        }
        assert!(
            fs::is_file(&link.join("SKILL.md")).unwrap(),
            "{provider:?}: link must resolve"
        );
    }
}

#[test]
fn materialise_prefixes_a_repo_skill_that_a_hall_skill_already_names() {
    let (_guard, root) = hall_with_promoted_feature();
    let worktree = Layout::at(root.clone()).repo_worktree(
        &RepoName::new("api").unwrap(),
        &BranchName::new("checkout").unwrap(),
    );
    write_repo_skill(
        &worktree.join(".claude/skills/ivar-probe-shared"),
        "ivar-probe-shared",
    );
    write_repo_skill(
        &root.join(".claude/skills/ivar-probe-shared"),
        "ivar-probe-shared",
    );

    let view_dir = checkout_view(&root, Provider::ClaudeCode);

    let skills = view_dir.join(".claude/skills");
    assert!(
        !fs::exists(&skills.join("ivar-probe-shared")).unwrap(),
        "the hall skill must not be shadowed"
    );
    let text = fs::read_text(&skills.join("api--ivar-probe-shared/SKILL.md"))
        .unwrap()
        .unwrap();
    assert!(
        text.starts_with("---\nname: api--ivar-probe-shared\n"),
        "{text}"
    );
}

#[test]
fn materialise_drops_a_repo_skill_removed_from_the_repo() {
    let (_guard, root) = hall_with_promoted_feature();
    let worktree = Layout::at(root.clone()).repo_worktree(
        &RepoName::new("api").unwrap(),
        &BranchName::new("checkout").unwrap(),
    );
    let dir = worktree.join(".claude/skills/ivar-probe-gone");
    write_repo_skill(&dir, "ivar-probe-gone");
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let view_dir = checkout_view(&root, Provider::Omp);
    assert!(fs::exists(&view_dir.join(".omp/skills/ivar-probe-gone")).unwrap());

    fs::remove_path(&dir).unwrap();
    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::Omp,
        &view_dir,
    )
    .unwrap();

    assert!(matches!(
        fs::read_symlink(&view_dir.join(".omp/skills/ivar-probe-gone")).unwrap(),
        fs::SymlinkTarget::Absent
    ));
}

/// Claude Code reads project settings only from `<cwd>/.claude/settings.json`,
/// so the view links the hall's protected copy, which carries ivar's hooks.
#[test]
fn a_claude_view_links_the_hall_settings() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let hall_settings = layout.root().join(Provider::CLAUDE_SETTINGS);
    for provider in Provider::ALL {
        let view_dir = layout.discovery_session(
            &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
        );
        let report = crate::action::session::view::materialise(
            &layout, &manifest, None, provider, &view_dir,
        )
        .unwrap();
        let settings = view_dir.join(".claude/settings.json");
        if provider == Provider::ClaudeCode {
            assert_eq!(
                fs::read_symlink(&settings).unwrap(),
                fs::SymlinkTarget::Target(hall_settings.clone()),
                "the view's settings.json must link the hall file"
            );
            let doc: serde_json::Value =
                serde_json::from_str(&fs::read_text(&settings).unwrap().unwrap()).unwrap();
            let commands: Vec<&str> = doc["hooks"]["PreToolUse"][0]["hooks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|hook| hook["command"].as_str().unwrap())
                .collect();
            assert!(
                commands.contains(&"ivar guard --provider claude-code"),
                "{doc}"
            );
            assert!(
                report
                    .warnings
                    .iter()
                    .all(|w| !w.code.starts_with("settings.")),
                "{:?}",
                report.warnings
            );
        } else {
            assert_eq!(
                fs::read_symlink(&settings).unwrap(),
                fs::SymlinkTarget::Absent,
                "{provider:?} views get no Claude settings"
            );
        }
    }
}

#[test]
fn rematerialising_a_claude_view_leaves_the_settings_link_unchanged() {
    use std::os::unix::fs::MetadataExt as _;

    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let view_dir = layout.discovery_session(
        &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
    );
    crate::action::session::view::materialise(
        &layout,
        &manifest,
        None,
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();
    let settings = view_dir.join(".claude/settings.json");
    let inode = std::fs::symlink_metadata(&settings).unwrap().ino();
    crate::action::session::view::materialise(
        &layout,
        &manifest,
        None,
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();
    // An unchanged link is never renamed over (replace_symlink_if_changed).
    assert_eq!(std::fs::symlink_metadata(&settings).unwrap().ino(), inode);
    assert_eq!(
        fs::read_symlink(&settings).unwrap(),
        fs::SymlinkTarget::Target(layout.root().join(Provider::CLAUDE_SETTINGS))
    );
}

#[test]
fn a_missing_hall_settings_file_warns_and_links_nothing() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    fs::remove_file(&layout.root().join(Provider::CLAUDE_SETTINGS)).unwrap();
    let view_dir = layout.discovery_session(
        &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
    );
    let report = crate::action::session::view::materialise(
        &layout,
        &manifest,
        None,
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == "settings.hall_missing"),
        "{:?}",
        report.warnings
    );
    assert_eq!(
        fs::read_symlink(&view_dir.join(".claude/settings.json")).unwrap(),
        fs::SymlinkTarget::Absent
    );
}

fn write_scoped_hall_skill(root: &camino::Utf8Path, name: &str, repos: &str) {
    let dir = Layout::at(root.to_path_buf()).hall_skills().join(name);
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        &format!("---\nname: {name}\ndescription: d\nrepos: {repos}\n---\n# body\n"),
    )
    .unwrap();
}

fn release_view(root: &camino::Utf8Path) -> Utf8PathBuf {
    let layout = Layout::at(root.to_path_buf());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let name = FeatureName::new("release").unwrap();
    let feature = Feature::read(&layout, &name).unwrap().unwrap();
    let view_dir = layout.feature_session(
        &name,
        &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
    );
    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();
    view_dir
}

#[test]
fn a_feature_session_skips_the_skills_of_a_repo_it_does_not_promote() {
    let (_guard, root) = hall_with_based_feature("main");
    let worktree = Layout::at(root.clone()).repo_worktree(
        &RepoName::new("api").unwrap(),
        &BranchName::new("main").unwrap(),
    );
    fs::restore_write_bits(&worktree).unwrap();
    write_repo_skill(&worktree.join(".claude/skills/api-only"), "api-only");
    write_scoped_hall_skill(&root, "api-hall", "[api]");

    let view_dir = release_view(&root);

    let skills = view_dir.join(".claude/skills");
    assert!(!fs::exists(&skills.join("api-only")).unwrap());
    assert!(!fs::exists(&skills.join("api-hall")).unwrap());
    // The repo itself stays linked for reading.
    assert!(fs::exists(&view_dir.join("api")).unwrap());
}

#[test]
fn a_promoted_repo_projects_its_skills_and_the_hall_skills_scoped_to_it() {
    let (_guard, root) = hall_with_promoted_feature();
    let worktree = Layout::at(root.clone()).repo_worktree(
        &RepoName::new("api").unwrap(),
        &BranchName::new("checkout").unwrap(),
    );
    write_repo_skill(&worktree.join(".claude/skills/api-only"), "api-only");
    write_scoped_hall_skill(&root, "api-hall", "[api, web]");
    write_scoped_hall_skill(&root, "web-hall", "[web]");

    let view_dir = checkout_view(&root, Provider::ClaudeCode);

    let skills = view_dir.join(".claude/skills");
    assert!(fs::is_file(&skills.join("api-only/SKILL.md")).unwrap());
    assert!(fs::is_file(&skills.join("api-hall/SKILL.md")).unwrap());
    assert!(!fs::exists(&skills.join("web-hall")).unwrap());
}

#[test]
fn a_repo_skill_named_like_a_scoped_hall_skill_is_prefixed() {
    let (_guard, root) = hall_with_promoted_feature();
    let worktree = Layout::at(root.clone()).repo_worktree(
        &RepoName::new("api").unwrap(),
        &BranchName::new("checkout").unwrap(),
    );
    write_repo_skill(&worktree.join(".claude/skills/shared"), "shared");
    write_scoped_hall_skill(&root, "shared", "[api]");

    let view_dir = checkout_view(&root, Provider::ClaudeCode);

    let skills = view_dir.join(".claude/skills");
    let hall = fs::read_text(&skills.join("shared/SKILL.md"))
        .unwrap()
        .unwrap();
    assert!(hall.contains("repos: [api]"), "{hall}");
    assert!(fs::is_file(&skills.join("api--shared/SKILL.md")).unwrap());
}

#[test]
fn a_discovery_session_projects_every_repo_skill_and_every_scoped_hall_skill() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let worktree = layout.repo_worktree(
        &RepoName::new("api").unwrap(),
        &BranchName::new("main").unwrap(),
    );
    fs::restore_write_bits(&worktree).unwrap();
    write_repo_skill(&worktree.join(".claude/skills/api-only"), "api-only");
    write_scoped_hall_skill(&root, "web-hall", "[web]");
    let view_dir = layout.discovery_session(
        &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
    );

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        None,
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    let skills = view_dir.join(".claude/skills");
    assert!(fs::is_file(&skills.join("api-only/SKILL.md")).unwrap());
    assert!(fs::is_file(&skills.join("web-hall/SKILL.md")).unwrap());
}

#[test]
fn reconnecting_after_promotion_swaps_the_projected_skills() {
    let (_guard, root) = hall_with_promoted_feature();
    write_scoped_hall_skill(&root, "api-hall", "[api]");
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let feature = checkout_feature(&layout);
    let view_dir = checkout_view(&root, Provider::ClaudeCode);
    let skills = view_dir.join(".claude/skills");
    assert!(fs::exists(&skills.join("api-hall")).unwrap());

    // The same view dir, now materialised for a feature promoting nothing.
    let mut unpromoted = feature;
    unpromoted.promotions.clear();
    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&unpromoted),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    assert!(!fs::exists(&skills.join("api-hall")).unwrap());
}
