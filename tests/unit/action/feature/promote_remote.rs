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
use crate::action::feature::promote::{PromoteInput, promote};
use crate::action::hall::{self, InitInput};
use crate::domain::name::HallName;
use crate::domain::provider::Provider;
use crate::store::layout::Layout;
use crate::store::manifest::{Manifest, Providers, Repo};
use crate::test_support::{git, hall_root, seeded_repo};

/// A hall declaring `api` (a local seeded origin), its bare clone made by
/// `sync`, and the feature `checkout`. Returns the origin too.
fn hall_with_feature() -> (tempfile::TempDir, Utf8PathBuf, Utf8PathBuf) {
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
    Manifest::write(&Layout::at(root.clone()), &manifest).unwrap();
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
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    (guard, root, origin)
}

fn rev_parse(cwd: &Utf8Path, revision: &str) -> String {
    let output = std::process::Command::new("git")
        .args(["rev-parse", revision])
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// A `checkout` branch with one commit on the origin, made after the bare
/// clone: only a fetch can learn it. Returns its tip.
fn checkout_on_origin(origin: &Utf8Path) -> String {
    git(origin, &["checkout", "-b", "checkout"]);
    std::fs::write(origin.join("remote-work.md"), "from the other machine\n").unwrap();
    git(origin, &["add", "remote-work.md"]);
    git(origin, &["commit", "-m", "remote work"]);
    let tip = rev_parse(origin, "HEAD");
    git(origin, &["checkout", "main"]);
    tip
}

fn bare(root: &Utf8Path) -> Utf8PathBuf {
    Layout::at(root.to_path_buf()).repo_bare(&RepoName::new("api").unwrap())
}

fn input() -> PromoteInput {
    PromoteInput {
        feature: "checkout".to_owned(),
        repo: "api".to_owned(),
        base: None,
    }
}

#[test]
fn promote_remote_adopts_a_branch_only_the_remote_has() {
    let (_guard, root, origin) = hall_with_feature();
    let tip = checkout_on_origin(&origin);

    let report = promote(&Ctx::new(root.clone()), input()).unwrap();

    assert!(report.is_clean(), "{:?}", report.warnings);
    assert!(report.value.adopted_branch);
    let worktree = root.join(".ivar/repos/api/checkout");
    assert_eq!(rev_parse(&worktree, "HEAD"), tip);
    assert!(worktree.join("remote-work.md").exists());
}

#[test]
fn promote_remote_still_creates_off_the_base_when_the_remote_lacks_the_branch() {
    let (_guard, root, origin) = hall_with_feature();

    let report = promote(&Ctx::new(root.clone()), input()).unwrap();

    assert!(report.is_clean(), "{:?}", report.warnings);
    assert!(!report.value.adopted_branch);
    assert_eq!(
        rev_parse(&root.join(".ivar/repos/api/checkout"), "HEAD"),
        rev_parse(&origin, "main")
    );
}

#[test]
fn promote_remote_falls_back_with_a_warning_when_the_fetch_fails() {
    let (_guard, root, origin) = hall_with_feature();
    checkout_on_origin(&origin);
    let gone = root.parent().unwrap().join("gone.git");
    git(
        &bare(&root),
        &["remote", "set-url", "origin", gone.as_str()],
    );

    let report = promote(&Ctx::new(root.clone()), input()).unwrap();

    assert!(!report.value.adopted_branch);
    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    assert_eq!(report.warnings[0].code, "feature.remote_fetch_failed");
    assert_eq!(report.warnings[0].subject, "api");
    assert_eq!(
        rev_parse(&root.join(".ivar/repos/api/checkout"), "HEAD"),
        rev_parse(&origin, "main")
    );
}

#[test]
fn promote_remote_tip_is_offered_only_when_the_bare_lacks_the_branch() {
    let (_guard, root, origin) = hall_with_feature();
    let tip = checkout_on_origin(&origin);
    let branch = BranchName::new("checkout").unwrap();

    assert_eq!(
        remote_branch_to_adopt(
            &crate::git::System,
            &Layout::at(root.clone()),
            &api(),
            &branch
        )
        .unwrap(),
        Some(tip)
    );

    git(&bare(&root), &["branch", "checkout", "main"]);
    assert_eq!(
        remote_branch_to_adopt(
            &crate::git::System,
            &Layout::at(root.clone()),
            &api(),
            &branch
        )
        .unwrap(),
        None
    );
}

fn api() -> RepoName {
    RepoName::new("api").unwrap()
}

/// A Smart Fetch sweep and a remote-branch lookup on one repo, at once, take
/// the per-repo lock in turn: neither loses git's ref lock, and the tracking
/// ref ends at the origin tip.
#[test]
fn remote_branch_lookup_and_a_smart_fetch_do_not_race_on_the_ref_lock() {
    let (_guard, root, origin) = hall_with_feature();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let branch = BranchName::new("checkout").unwrap();
    for round in 0..4 {
        std::fs::write(origin.join("MAIN.md"), format!("{round}\n")).unwrap();
        git(&origin, &["add", "MAIN.md"]);
        git(&origin, &["commit", "-m", "advance main"]);

        std::thread::scope(|scope| {
            let sweep = scope.spawn(|| {
                crate::action::repo::pull::refresh_all(
                    &crate::git::System,
                    &layout,
                    &manifest,
                    &crate::infra::progress::Silent,
                )
            });
            let lookup = scope
                .spawn(|| remote_branch_to_adopt(&crate::git::System, &layout, &api(), &branch));
            for (name, status) in sweep.join().unwrap() {
                assert_eq!(
                    status,
                    crate::action::repo::pull::PullStatus::Refreshed,
                    "{name}"
                );
            }
            lookup.join().unwrap().unwrap();
        });

        assert_eq!(
            rev_parse(&bare(&root), "refs/remotes/origin/main"),
            rev_parse(&origin, "main")
        );
    }
}
