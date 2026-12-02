#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::action::Ctx;
use crate::action::feature::create::{CreateInput, create};
use crate::action::feature::remote::push::{SyncScope, sync_feature};
use crate::action::hall::{InitInput, SyncRequest, Trigger, init, sync_hall};
use crate::git;
use crate::test_support::hall_root;

fn git(cwd: &Utf8Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed in {cwd}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// A git hall on `main` tracking a bare `origin`, holding the feature
/// `checkout` with no repo, never pushed.
fn hall() -> (tempfile::TempDir, Utf8PathBuf, Utf8PathBuf) {
    let (guard, root) = hall_root();
    let base = root.parent().unwrap().to_owned();
    let remote = base.join("remote.git");
    git(
        &base,
        &[
            "init",
            "--bare",
            "--initial-branch",
            "main",
            remote.as_str(),
        ],
    );
    let ctx = Ctx::new(root.clone());
    init(
        &ctx,
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: None,
            provider: None,
            git: true,
            origin: None,
        },
    )
    .unwrap();
    for (key, value) in [
        ("user.name", "ivar tests"),
        ("user.email", "tests@ivar.invalid"),
        ("commit.gpgsign", "false"),
        ("core.hooksPath", ".git/hooks"),
    ] {
        git(&root, &["config", key, value]);
    }
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "first"]);
    git(&root, &["remote", "add", "origin", remote.as_str()]);
    git(&root, &["push", "-u", "origin", "main"]);
    create(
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
    (guard, root, remote)
}

fn checkout() -> FeatureName {
    FeatureName::new("checkout").unwrap()
}

/// The sha `refs/ivar/features/checkout` names on `remote`, if any.
fn remote_snapshot(root: &Utf8Path, remote: &Utf8Path) -> Option<String> {
    let listed = git(
        root,
        &["ls-remote", remote.as_str(), "refs/ivar/features/checkout"],
    );
    listed.split_whitespace().next().map(str::to_owned)
}

/// Publish `checkout` explicitly, as `feature push` would, then change it.
fn published_and_edited(layout: &Layout) -> String {
    let warnings = sync_feature(layout, &git::System, &checkout(), SyncScope::SnapshotOnly);
    assert!(warnings.is_empty(), "{warnings:?}");
    let sha = RemoteRecord::read(layout, &checkout())
        .unwrap()
        .snapshot
        .unwrap();
    std::fs::write(
        layout.feature_dir(&checkout()).join("plan.md"),
        "# Plan, edited\n",
    )
    .unwrap();
    sha
}

#[test]
fn hall_sync_never_publishes_a_feature_for_the_first_time() {
    let (_guard, root, remote) = hall();
    let layout = Layout::at(root.clone());

    assert!(changed_features(&layout, &git::System).unwrap().is_empty());
    let sync = sync_hall(&layout, &git::System, &SyncRequest::manual());

    assert!(sync.warnings.is_empty(), "{:?}", sync.warnings);
    assert_eq!(remote_snapshot(&root, &remote), None);
}

#[test]
fn hall_sync_pushes_a_changed_snapshot_and_then_leaves_it_alone() {
    let (_guard, root, remote) = hall();
    let layout = Layout::at(root.clone());
    let published = published_and_edited(&layout);
    assert_eq!(
        changed_features(&layout, &git::System).unwrap(),
        vec![checkout()]
    );

    let sync = sync_hall(&layout, &git::System, &SyncRequest::manual());

    assert!(sync.warnings.is_empty(), "{:?}", sync.warnings);
    let sha = remote_snapshot(&root, &remote).unwrap();
    assert_ne!(sha, published);
    let record = RemoteRecord::read(&layout, &checkout()).unwrap();
    assert_eq!(record.snapshot.as_deref(), Some(sha.as_str()));
    assert!(changed_features(&layout, &git::System).unwrap().is_empty());

    // Unchanged: no remote is asked, so an unreachable one costs nothing.
    git(
        &root,
        &["remote", "set-url", "origin", "/nonexistent/hall.git"],
    );
    let again = sync_hall(&layout, &git::System, &SyncRequest::manual());
    assert!(again.warnings.is_empty(), "{:?}", again.warnings);
}

#[test]
fn hall_sync_run_by_ivar_pushes_no_snapshot_when_auto_push_is_off() {
    let (_guard, root, remote) = hall();
    let published = published_and_edited(&Layout::at(root.clone()));
    let path = root.join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["auto_push"] = serde_json::json!(false);
    std::fs::write(&path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();

    let request = SyncRequest {
        trigger: Trigger::Automatic,
        operation: None,
    };
    let sync = sync_hall(&Layout::at(root.clone()), &git::System, &request);

    assert!(sync.warnings.is_empty(), "{:?}", sync.warnings);
    assert_eq!(remote_snapshot(&root, &remote), Some(published));
}

#[test]
fn hall_sync_warns_when_the_features_dir_cannot_be_listed() {
    let (_guard, root, _remote) = hall();
    let layout = Layout::at(root.clone());
    let dir = layout.features_dir();
    std::fs::remove_dir_all(&dir).unwrap();
    std::fs::write(&dir, "not a directory").unwrap();

    let sync = sync_hall(&layout, &git::System, &SyncRequest::manual());

    let codes: Vec<&str> = sync.warnings.iter().map(|warning| warning.code).collect();
    assert_eq!(
        codes,
        vec!["hall.feature_push_failed"],
        "{:?}",
        sync.warnings
    );
}

#[test]
fn hall_sync_is_silent_without_a_features_dir() {
    let (_guard, root, _remote) = hall();
    let layout = Layout::at(root.clone());
    std::fs::remove_dir_all(layout.features_dir()).unwrap();

    assert!(changed_features(&layout, &git::System).unwrap().is_empty());
}
