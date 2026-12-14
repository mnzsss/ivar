//! Unit tests for `crate::action::session::start`.
//!
//! Physically located here but compiled inside the library crate via `#[path]`
//! so `use super::*` reaches private parent items.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8PathBuf;

use super::*;
use crate::action::feature::create::{self as feature_create, CreateInput};
use crate::action::feature::promote::{self as feature_promote, PromoteInput};
use crate::action::hall::{self, InitInput};
use crate::action::plan::create::{self as plan_create, CreateInput as PlanCreateInput};
use crate::action::session::conversion::{self, ConvertInput};
use crate::action::session::env::SessionEnv;
use crate::domain::name::{BranchName, HallName, RepoName};
use crate::domain::provider::Provider;
use crate::error::WriteHuman;
use crate::infra::fs;
use crate::store::manifest::{Manifest, Providers, Repo};
use crate::test_support::{
    FakeT3, enable_t3_host, fake_t3_command, fake_t3_on_this_thread, git, hall_root, seeded_repo,
};

fn hall_with_promoted_feature() -> (tempfile::TempDir, Utf8PathBuf) {
    crate::test_support::copied_hall("start:promoted", build_hall_with_promoted_feature)
}

fn build_hall_with_promoted_feature() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    hall::init(
        &ctx,
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: Some("acme".to_owned()),
            provider: None,
            git: false,
            origin: None,
        },
    )
    .unwrap();
    crate::test_support::drop_policy_section(&root);

    let origin = seeded_repo(&root.parent().unwrap().join("origins").join("api"), "main");
    let layout = Layout::at(root.clone());
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![Repo::new(
            RepoName::new("api").unwrap(),
            origin.as_str(),
            BranchName::new("main").unwrap(),
        )],
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();

    feature_create::create(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    feature_promote::promote(
        &ctx,
        PromoteInput {
            feature: "checkout".to_owned(),
            repo: "api".to_owned(),
            base: None,
        },
    )
    .unwrap();

    (guard, root)
}

#[test]
fn materialise_view_dir_symlinks_promoted_repos() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let view_dir = layout.feature_session(
        &FeatureName::new("checkout").unwrap(),
        &crate::domain::name::SessionId::new("2c6e6f1e-2d8a-4b3a-9c2a-6a7f6f9a1b2c").unwrap(),
    );

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    let link = view_dir.join("api");
    assert!(
        fs::is_dir(&link).unwrap(),
        "the api symlink must resolve to a dir"
    );
    let target = match fs::read_symlink(&link).unwrap() {
        fs::SymlinkTarget::Target(path) => path,
        other => panic!("expected a symlink, got {other:?}"),
    };
    assert!(
        target.as_str().contains(".ivar/repos/api/checkout"),
        "the symlink must point at the feature worktree: {target}"
    );
}

/// `<view_dir>/.claude` must be a
/// real directory, never a symlink to the hall's own — a symlinked one
/// would send a later per-session `settings.json` write into
/// `hall/.claude`, applying one workstream's write guard to every session
/// sharing the hall.
#[test]
fn materialise_view_dir_makes_the_config_dir_real_not_a_symlink() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let view_dir = layout.feature_session(
        &FeatureName::new("checkout").unwrap(),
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

    let config_dir = view_dir.join(Provider::ClaudeCode.config_dir());
    assert!(
        fs::is_dir(&config_dir).unwrap(),
        "the config dir must exist and resolve to a directory"
    );
    assert_eq!(
        fs::read_symlink(&config_dir).unwrap(),
        fs::SymlinkTarget::NotASymlink,
        "the config dir itself must be a real directory, not a symlink"
    );
}

/// `commands/` inside the real config dir must still be the hall's own,
/// so the hall's shipped `/ivar-*` commands reach the agent.
#[test]
fn materialise_view_dir_symlinks_hall_commands_into_the_config_dir() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let view_dir = layout.feature_session(
        &FeatureName::new("checkout").unwrap(),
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

    let commands_link = view_dir
        .join(Provider::ClaudeCode.config_dir())
        .join("commands");
    let target = read_link_target(&commands_link);
    assert_eq!(
        target,
        layout.commands_dir(&Provider::ClaudeCode),
        "commands/ must resolve to the hall's own commands dir"
    );
    assert!(
        fs::is_file(&commands_link.join("ivar-review.md")).unwrap(),
        "a shipped ivar-* command must be reachable through the symlink"
    );
}

/// The view dir is re-materialised on every `session connect`; the config
/// dir and its commands symlink must stay stable across repeated
/// materialisation, not churn or error out the second time.
#[test]
fn materialise_view_dir_is_stable_across_repeated_materialisation() {
    let (_guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let view_dir = layout.feature_session(
        &FeatureName::new("checkout").unwrap(),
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
    let commands_link = view_dir
        .join(Provider::ClaudeCode.config_dir())
        .join("commands");
    let first_target = read_link_target(&commands_link);

    // Re-materialise, exactly as `session connect` would.
    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();

    assert!(
        fs::is_dir(&view_dir.join(Provider::ClaudeCode.config_dir())).unwrap(),
        "the config dir must still be a real directory after re-materialisation"
    );
    assert_eq!(
        fs::read_symlink(&view_dir.join(Provider::ClaudeCode.config_dir())).unwrap(),
        fs::SymlinkTarget::NotASymlink,
        "the config dir must still not be a symlink after re-materialisation"
    );
    let second_target = read_link_target(&commands_link);
    assert_eq!(
        first_target, second_target,
        "the commands symlink must point at the same place after re-materialisation"
    );
}

#[test]
fn resolve_provider_uses_the_manifest_default_when_absent() {
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![],
    )
    .unwrap();

    assert_eq!(
        resolve_provider(&manifest, None).unwrap(),
        Provider::ClaudeCode
    );
    assert_eq!(
        resolve_provider(&manifest, Some("opencode")).unwrap(),
        Provider::OpenCode
    );
    assert!(resolve_provider(&manifest, Some("nope")).is_err());
}

/// The symlink target `link` points at, panicking on anything else.
fn read_link_target(link: &camino::Utf8Path) -> Utf8PathBuf {
    match fs::read_symlink(link).unwrap() {
        fs::SymlinkTarget::Target(target) => target,
        other => panic!("expected a symlink, got {other:?}"),
    }
}

/// Undo the read-only guards materialisation applied, so the TempDir can
/// clean up after the test.
fn unguard_worktrees(root: &camino::Utf8Path) {
    let repos = root.join(".ivar/repos");
    if !fs::is_dir(&repos).unwrap() {
        return;
    }
    for repo in fs::read_dir(&repos).unwrap() {
        for worktree in fs::read_dir(&repo).unwrap() {
            let _ = fs::restore_write_bits(&worktree);
        }
    }
}

/// The manifest of the hall at `root`.
fn manifest_of(root: &camino::Utf8Path) -> Manifest {
    Manifest::read(&Layout::at(root.to_path_buf()))
        .unwrap()
        .unwrap()
}

/// Build a sorted, deduplicated, qualified MCP allowlist from a manifest.
///
/// This is the allowlist that gets serialised into `--settings` for Claude.
/// Extracted so its invariants are testable without spawning a provider.
fn mcp_allowlist(manifest: &Manifest, hall: &HallName) -> Vec<String> {
    let mut names: Vec<String> = manifest
        .mcp_servers()
        .iter()
        .map(|server| server.materialised_name(hall))
        .collect();
    names.sort();
    names.dedup();
    names
}

/// The feature record every materialisation test binds, from the promoted
/// hall's `checkout` feature.
fn checkout_feature(layout: &Layout) -> Feature {
    Feature::read(layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap()
}

/// Write `name` at the root of `worktree`, lifting the root-only read-only
/// guard first (materialisation clears it on default-branch worktrees).
fn write_root_instructions(worktree: &camino::Utf8Path, name: &str, body: &str) {
    fs::restore_write_bits(worktree).unwrap();
    fs::write_text(&worktree.join(name), body).unwrap();
}

/// The promoted `api` feature worktree of the `checkout` hall.
fn api_feature_worktree(root: &camino::Utf8Path) -> Utf8PathBuf {
    Layout::at(root.to_path_buf()).repo_worktree(
        &RepoName::new("api").unwrap(),
        &BranchName::new("checkout").unwrap(),
    )
}

fn write_repo_skill(dir: &camino::Utf8Path, name: &str) {
    fs::ensure_dir(dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        &format!("---\nname: {name}\ndescription: d\n---\n# body\n"),
    )
    .unwrap();
}

fn checkout_view(root: &camino::Utf8Path, provider: Provider) -> Utf8PathBuf {
    let layout = Layout::at(root.to_path_buf());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let view_dir = layout.feature_session(
        &FeatureName::new("checkout").unwrap(),
        &crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap(),
    );
    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        provider,
        &view_dir,
    )
    .unwrap();
    view_dir
}

/// A hall whose `api` origin has `main` plus a `develop` carrying
/// `DEVELOP.md`, synced (so the bare holds both branches but only the
/// `main` worktree exists), with an unpromoted feature `release` whose
/// declared base is `base`.
fn hall_with_based_feature(base: &str) -> (tempfile::TempDir, Utf8PathBuf) {
    crate::test_support::copied_hall(&format!("start:based:{base}"), || {
        build_hall_with_based_feature(base)
    })
}

fn build_hall_with_based_feature(base: &str) -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    hall::init(
        &ctx,
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: Some("acme".to_owned()),
            provider: None,
            git: false,
            origin: None,
        },
    )
    .unwrap();

    let origin = seeded_repo(&root.parent().unwrap().join("origins").join("api"), "main");
    git(&origin, &["checkout", "-b", "develop"]);
    std::fs::write(origin.join("DEVELOP.md"), "develop\n").unwrap();
    git(&origin, &["add", "DEVELOP.md"]);
    git(&origin, &["commit", "-m", "develop"]);
    git(&origin, &["checkout", "main"]);

    let layout = Layout::at(root.clone());
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![Repo::new(
            RepoName::new("api").unwrap(),
            origin.as_str(),
            BranchName::new("main").unwrap(),
        )],
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();

    feature_create::create(
        &ctx,
        CreateInput {
            name: "release".to_owned(),
            branch: None,
            base: Some(base.to_owned()),
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    (guard, root)
}

/// Cut the `develop` base worktree by hand — what `base_view::prepare`
/// does during a real `session start`.
fn add_develop_worktree(layout: &Layout) -> Utf8PathBuf {
    let api = RepoName::new("api").unwrap();
    let worktree = layout.repo_worktree(&api, &BranchName::new("develop").unwrap());
    git(
        &layout.repo_bare(&api),
        &["worktree", "add", worktree.as_str(), "develop"],
    );
    worktree
}

fn new_session_id() -> crate::domain::name::SessionId {
    crate::domain::name::SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap()
}

fn t3_input(feature: &str) -> StartInput {
    StartInput {
        feature: Some(feature.to_owned()),
        resume: false,
        provider: Some("t3".to_owned()),
        detached: false,
        relay: false,
        prompt: None,
        profile: None,
        capture: false,
    }
}

#[path = "start_detached.rs"]
mod detached;

#[path = "start_fetch_relay.rs"]
mod fetch_relay;

#[path = "start_instructions.rs"]
mod instructions;

#[path = "start_pointers.rs"]
mod pointers;

#[path = "start_view_dir.rs"]
mod view_dir;

#[path = "start_view_links.rs"]
mod view_links;

#[path = "start_base_view.rs"]
mod base_view;

#[test]
fn capture_purge_keeps_live_and_unexpired_sessions() {
    use std::fs::{self, FileTimes};
    use std::os::unix::fs::symlink;
    use std::time::Duration;

    let (_hall, root) = hall_root();
    let layout = Layout::at(root);
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(2_000_000);
    let cutoff = now - Duration::from_secs(7 * 24 * 60 * 60);
    let expired = cutoff - Duration::from_secs(1);
    let id = || SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap();
    let (old, live, fresh, boundary, empty) = (id(), id(), id(), id(), id());
    for (session, name, time) in [
        (&old, "old.md", expired),
        (&live, "old.md", expired),
        (&fresh, "old.md", expired),
        (&fresh, "new.md", now),
        (&boundary, "boundary.md", cutoff),
    ] {
        captures::create_file(&layout, session, name)
            .unwrap()
            .set_times(FileTimes::new().set_modified(time))
            .unwrap();
    }
    captures::create_session_dir(&layout, &empty).unwrap();
    let outside = layout.root().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("keep.md"), "keep").unwrap();
    let root = layout.captures_dir();
    symlink(&outside, root.join("symlink")).unwrap();
    symlink(
        outside.join("keep.md"),
        root.join(old.as_str()).join("link.md"),
    )
    .unwrap();
    fs::write(root.join("stray.md"), "keep").unwrap();
    fs::create_dir_all(layout.discovery_session(&live)).unwrap();

    assert!(purge_captures(&layout, now).is_empty());
    assert!(!root.join(old.as_str()).exists());
    for keep in [&live, &fresh, &boundary, &empty] {
        assert!(root.join(keep.as_str()).is_dir());
    }
    assert!(
        root.join("symlink")
            .symlink_metadata()
            .unwrap()
            .is_symlink()
    );
    assert!(root.join("stray.md").is_file());
    assert!(outside.join("keep.md").is_file());
}
