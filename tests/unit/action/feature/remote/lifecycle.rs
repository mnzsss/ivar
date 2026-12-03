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
use crate::action::feature::delete::{DeleteInput, Descendants, delete};
use crate::action::feature::remote::push::{SyncScope, sync_feature};
use crate::action::feature::rename::{RenameInput, RenameOutcome, rename};
use crate::action::hall::{InitInput, init};
use crate::error::Outcome;
use crate::store::feature::remote::RemoteRecord;
use crate::test_support::hall_root;

const CHECKOUT_REF: &str = "refs/ivar/features/checkout";
const BILLING_REF: &str = "refs/ivar/features/billing";

pub(crate) fn git(cwd: &Utf8Path, args: &[&str]) -> String {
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

pub(crate) fn checkout() -> FeatureName {
    FeatureName::new("checkout").unwrap()
}

/// A git hall on `main` tracking a bare `origin`, holding the feature
/// `checkout` (no repo) whose snapshot is on `origin` and named by its
/// `remote.json`. Built once per process and copied into each test.
pub(crate) fn pushed_hall() -> (tempfile::TempDir, Utf8PathBuf, Utf8PathBuf) {
    let (guard, root) = crate::test_support::copied_hall("remote:pushed", || {
        let (guard, root, _) = build_pushed_hall();
        (guard, root)
    });
    let remote = root.parent().unwrap().join("remote.git");
    (guard, root, remote)
}

fn build_pushed_hall() -> (tempfile::TempDir, Utf8PathBuf, Utf8PathBuf) {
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
    let warnings = sync_feature(
        &Layout::at(root.clone()),
        &git::System,
        &checkout(),
        SyncScope::SnapshotOnly,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    (guard, root, remote)
}

/// The sha `refname` names on `remote`, if any.
pub(crate) fn remote_tip(root: &Utf8Path, remote: &Utf8Path, refname: &str) -> Option<String> {
    let listed = git(root, &["ls-remote", remote.as_str(), refname]);
    listed.split_whitespace().next().map(str::to_owned)
}

fn rename_to_billing(root: &Utf8Path) -> Outcome<RenameOutcome> {
    rename(
        &Ctx::new(root.to_owned()),
        RenameInput {
            feature: "checkout".to_owned(),
            name: Some("billing".to_owned()),
            branch: None,
        },
    )
}

fn forget_the_push(root: &Utf8Path) {
    std::fs::remove_file(Layout::at(root.to_owned()).remote_record(&checkout())).unwrap();
    git(
        root,
        &["remote", "set-url", "origin", "/nonexistent/hall.git"],
    );
}

#[test]
fn delete_snapshot_ref_removes_the_recorded_ref() {
    let (_guard, root, remote) = pushed_hall();

    let warning = delete_snapshot_ref(&Layout::at(root.clone()), &git::System, &checkout());

    assert!(warning.is_none(), "{warning:?}");
    assert_eq!(remote_tip(&root, &remote, CHECKOUT_REF), None);
}

#[test]
fn delete_snapshot_ref_asks_no_remote_on_a_hall_without_upstream() {
    let (_guard, root, _remote) = pushed_hall();
    git(&root, &["branch", "--unset-upstream"]);
    git(
        &root,
        &["remote", "set-url", "origin", "/nonexistent/hall.git"],
    );

    let warning = delete_snapshot_ref(&Layout::at(root), &git::System, &checkout());

    assert!(warning.is_none(), "{warning:?}");
}

/// A ref this machine never recorded (here: `remote.json` gone, as on a
/// hall that only ever saw another machine push) is still asked about and
/// removed.
#[test]
fn feature_delete_removes_a_snapshot_ref_this_machine_never_recorded() {
    let (_guard, root, remote) = pushed_hall();
    std::fs::remove_file(Layout::at(root.clone()).remote_record(&checkout())).unwrap();
    assert!(remote_tip(&root, &remote, CHECKOUT_REF).is_some());

    let report = delete(
        &Ctx::new(root.clone()),
        DeleteInput {
            name: "checkout".to_owned(),
            force: false,
            descendants: Descendants::Ask,
        },
    )
    .unwrap();

    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(remote_tip(&root, &remote, CHECKOUT_REF), None);
}

#[test]
fn delete_snapshot_ref_turns_an_unreachable_remote_into_one_warning() {
    let (_guard, root, _remote) = pushed_hall();
    git(
        &root,
        &["remote", "set-url", "origin", "/nonexistent/hall.git"],
    );

    let warning =
        delete_snapshot_ref(&Layout::at(root), &git::System, &checkout()).expect("one warning");

    assert_eq!(warning.code, "feature.ref_delete_failed");
    assert_eq!(warning.subject, "checkout");
    assert!(
        !warning.is_advisory(),
        "a recorded snapshot left behind must change the exit code"
    );
}

#[test]
fn an_unreachable_remote_for_a_feature_never_recorded_is_an_advisory_warning() {
    let (_guard, root, _remote) = pushed_hall();
    std::fs::remove_file(Layout::at(root.clone()).remote_record(&checkout())).unwrap();
    git(
        &root,
        &["remote", "set-url", "origin", "/nonexistent/hall.git"],
    );

    let warning =
        delete_snapshot_ref(&Layout::at(root), &git::System, &checkout()).expect("one warning");

    assert_eq!(warning.code, "feature.ref_delete_failed");
    assert!(
        warning.is_advisory(),
        "offline teardown of an unpublished feature keeps exit 0"
    );
}

#[test]
fn feature_delete_removes_the_snapshot_ref() {
    let (_guard, root, remote) = pushed_hall();

    let report = delete(
        &Ctx::new(root.clone()),
        DeleteInput {
            name: "checkout".to_owned(),
            force: false,
            descendants: Descendants::Ask,
        },
    )
    .unwrap();

    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(report.value.feature_removed);
    assert_eq!(remote_tip(&root, &remote, CHECKOUT_REF), None);
}

#[test]
fn feature_rename_moves_the_snapshot_ref_to_the_new_name() {
    let (_guard, root, remote) = pushed_hall();
    let before = remote_tip(&root, &remote, CHECKOUT_REF).unwrap();

    let report = rename_to_billing(&root).unwrap();

    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(remote_tip(&root, &remote, CHECKOUT_REF), None);
    let moved = remote_tip(&root, &remote, BILLING_REF).expect("the ref moved");
    assert_eq!(git(&root, &["rev-parse", &format!("{moved}^")]), before);
    let shown = git(&root, &["show", &format!("{moved}:feature.json")]);
    let feature: serde_json::Value = serde_json::from_str(&shown).unwrap();
    assert_eq!(feature["name"], "billing", "{shown}");
    let billing = FeatureName::new("billing").unwrap();
    let record = RemoteRecord::read(&Layout::at(root), &billing).unwrap();
    assert_eq!(record.snapshot, Some(moved));
}

#[test]
fn feature_rename_of_a_feature_never_pushed_moves_no_ref() {
    let (_guard, root, remote) = pushed_hall();
    let before = remote_tip(&root, &remote, CHECKOUT_REF);
    forget_the_push(&root);

    rename_to_billing(&root).unwrap();

    assert_eq!(remote_tip(&root, &remote, CHECKOUT_REF), before);
    assert_eq!(remote_tip(&root, &remote, BILLING_REF), None);
}

#[test]
fn feature_rename_refuses_a_name_whose_snapshot_ref_the_remote_holds() {
    let (_guard, root, remote) = pushed_hall();
    git(&root, &["push", "origin", &format!("HEAD:{BILLING_REF}")]);

    let failure = rename_to_billing(&root).unwrap_err();

    assert_eq!(failure.code, "rename.blocked");
    let details = failure.details.expect("the blockers");
    assert_eq!(details[0]["scope"], "snapshot");
    assert_eq!(details[0]["subject"], "billing");
    assert!(remote_tip(&root, &remote, CHECKOUT_REF).is_some());
}
