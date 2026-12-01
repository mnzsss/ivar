#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::action::feature::create::{CreateInput, create};
use crate::action::hall::{InitInput, init};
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

/// A git hall on `main` with one commit and a bare `origin`, tracked only
/// when `upstream` is true, holding the feature `checkout` with no repo.
fn hall(upstream: bool) -> (tempfile::TempDir, Utf8PathBuf, Utf8PathBuf) {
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
    if upstream {
        git(&root, &["push", "-u", "origin", "main"]);
    }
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

#[test]
fn snapshot_ref_puts_the_feature_under_refs_ivar_features() {
    assert_eq!(snapshot_ref(&checkout()), "refs/ivar/features/checkout");
}

#[test]
fn sync_feature_turns_a_hall_without_upstream_into_one_warning() {
    let (_guard, root, _remote) = hall(false);

    let warnings = sync_feature(&Layout::at(root), &checkout(), SyncScope::SnapshotOnly);

    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].code, "feature.sync_refused");
    assert_eq!(warnings[0].subject, "checkout");
    assert!(
        warnings[0].what.contains("feature.remote_absent"),
        "{}",
        warnings[0].what
    );
}

#[test]
fn sync_feature_does_nothing_when_auto_push_is_off() {
    let (_guard, root, remote) = hall(true);
    let path = root.join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["auto_push"] = serde_json::json!(false);
    std::fs::write(&path, serde_json::to_string_pretty(&manifest).unwrap()).unwrap();

    let warnings = sync_feature(
        &Layout::at(root.clone()),
        &checkout(),
        SyncScope::SnapshotAndBranches,
    );

    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(
        git(&root, &["ls-remote", remote.as_str(), "refs/ivar/*"]),
        ""
    );
}

#[test]
fn sync_feature_snapshot_only_pushes_the_ref_and_records_it() {
    let (_guard, root, remote) = hall(true);
    let layout = Layout::at(root.clone());

    let warnings = sync_feature(&layout, &checkout(), SyncScope::SnapshotOnly);

    assert!(warnings.is_empty(), "{warnings:?}");
    let listed = git(
        &root,
        &["ls-remote", remote.as_str(), "refs/ivar/features/checkout"],
    );
    let sha = listed.split_whitespace().next().unwrap().to_owned();
    let record = RemoteRecord::read(&layout, &checkout()).unwrap();
    assert_eq!(record.snapshot.as_deref(), Some(sha.as_str()));
    assert!(record.branches.is_empty());
    assert_eq!(
        record.tree.as_deref(),
        Some(git(&root, &["rev-parse", &format!("{sha}^{{tree}}")]).as_str())
    );
    let tree = git(&root, &["ls-tree", "-r", "--name-only", &sha]);
    assert!(tree.lines().any(|path| path == "feature.json"), "{tree}");
    assert!(!tree.lines().any(|path| path.ends_with(".lock")), "{tree}");
}
