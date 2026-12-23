#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};

use super::*;
use crate::action::hall::{self, InitInput};
use crate::error::Status;
use crate::store::layout::Layout;
use crate::test_support::{git, hall_root};

fn hall_with_origin() -> (tempfile::TempDir, Utf8PathBuf, Utf8PathBuf) {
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
    git(&root, &["init", "--initial-branch", "main", "-q"]);
    let origin = root.parent().unwrap().join("origins/hall.git");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "--bare", "-q"]);
    git(&root, &["remote", "add", "origin", origin.as_str()]);
    (guard, root, origin)
}

fn local(name: &str) -> CreateInput {
    CreateInput {
        name: name.to_owned(),
        mode: CreateMode::Local,
        default_branch: None,
    }
}

fn remote_refs(git_dir: &Utf8Path) -> String {
    let out = std::process::Command::new("git")
        .args([
            "--git-dir",
            git_dir.as_str(),
            "for-each-ref",
            "--format=%(refname)",
        ])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn create_local_pushes_a_readme_under_the_prefix_and_registers_the_repo() {
    let (_guard, root, origin) = hall_with_origin();
    let ctx = Ctx::new(root.clone());

    let report = create(&ctx, local("notes")).unwrap();

    assert!(report.is_clean());
    assert_eq!(report.value.ref_prefix.as_deref(), Some("repos/notes/"));
    assert_eq!(remote_refs(&origin).trim(), "refs/heads/repos/notes/main");
    assert_eq!(
        std::fs::read_to_string(root.join(".ivar/repos/notes/main/README.md")).unwrap(),
        "# notes\n"
    );
    let manifest = crate::action::read_manifest(&Layout::at(root.clone())).unwrap();
    assert_eq!(manifest.repos()[0].url(), origin.as_str());
    assert_eq!(manifest.repos()[0].ref_prefix(), Some("repos/notes/"));
}

#[test]
fn create_local_in_a_hall_without_origin_is_refused_before_any_write() {
    let (_guard, root, _) = hall_with_origin();
    git(&root, &["remote", "remove", "origin"]);
    let ctx = Ctx::new(root.clone());

    let error = create(&ctx, local("notes")).unwrap_err();

    assert_eq!(error.status, Status::Blocked);
    assert_eq!(error.code, "repo.hall_has_no_origin");
    assert!(!root.join(".ivar/repos/notes").exists());
}

#[test]
fn create_local_in_a_hall_made_with_init_git_suggests_init_origin() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    let report = hall::init(
        &ctx,
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: Some("acme".to_owned()),
            provider: None,
            git: true,
            origin: None,
        },
    )
    .unwrap();
    assert!(report.value.git);

    let error = create(&ctx, local("notes")).unwrap_err();

    assert_eq!(error.code, "repo.hall_has_no_origin");
    assert!(
        error
            .fix_actions
            .iter()
            .any(|fix| fix.what.contains("ivar init --origin <url>")),
        "{error:?}"
    );
}

#[test]
fn init_origin_then_create_local_pushes_under_the_prefix() {
    let (_guard, root) = hall_root();
    let origin = root.parent().unwrap().join("origins/hall.git");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "--bare", "-q"]);
    let ctx = Ctx::new(root.clone());
    hall::init(
        &ctx,
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: Some("acme".to_owned()),
            provider: None,
            git: false,
            origin: Some(origin.as_str().to_owned()),
        },
    )
    .unwrap();

    let report = create(&ctx, local("notes")).unwrap();

    assert!(report.is_clean());
    assert_eq!(remote_refs(&origin).trim(), "refs/heads/repos/notes/main");
    let manifest = crate::action::read_manifest(&Layout::at(root.clone())).unwrap();
    assert_eq!(manifest.repos()[0].url(), origin.as_str());
}

#[test]
fn create_local_refuses_a_name_already_in_the_manifest_without_pushing() {
    let (_guard, root, origin) = hall_with_origin();
    let ctx = Ctx::new(root.clone());
    create(&ctx, local("notes")).unwrap();
    let before = remote_refs(&origin);

    let error = create(&ctx, local("notes")).unwrap_err();

    assert_eq!(error.status, Status::Blocked);
    assert_eq!(remote_refs(&origin), before);
}

/// The credential is in the hall's own git config, which nobody commits;
/// `ivar.json` is committed.
#[test]
fn create_local_never_declares_the_credential_of_the_hall_origin() {
    let (_guard, root, origin) = hall_with_origin();
    let with_credential = format!("file://me:s3cr3t@localhost{origin}");
    git(&root, &["remote", "set-url", "origin", &with_credential]);

    let report = create(&Ctx::new(root.clone()), local("notes")).unwrap();

    let without = format!("file://me@localhost{origin}");
    let manifest = crate::action::read_manifest(&Layout::at(root.clone())).unwrap();
    assert_eq!(manifest.repos()[0].url(), without);
    assert_eq!(report.value.url, without);
    assert_eq!(remote_refs(&origin).trim(), "refs/heads/repos/notes/main");
}

#[test]
fn a_first_push_refused_without_the_origin_credential_says_why_and_leaves_nothing() {
    let (_guard, root, origin) = hall_with_origin();
    let gone = format!("file://me:s3cr3t@localhost{origin}/gone");
    git(&root, &["remote", "set-url", "origin", &gone]);

    let error = create(&Ctx::new(root.clone()), local("notes")).unwrap_err();

    assert_eq!(error.code, "repo.seed_push_failed");
    let shown = serde_json::to_string(&error).unwrap();
    assert!(!shown.contains("s3cr3t"), "{shown}");
    assert!(shown.contains("`ivar.json` is committed"), "{shown}");
    assert!(shown.contains("gh auth setup-git"), "{shown}");
    let manifest = crate::action::read_manifest(&Layout::at(root.clone())).unwrap();
    assert!(manifest.repos().is_empty());
    assert!(!root.join(".ivar/repos/notes").exists());
}

/// Without a credential to leave out, the hint would name the wrong cause.
#[test]
fn a_first_push_refused_for_another_reason_names_no_credential() {
    let (_guard, root, origin) = hall_with_origin();
    git(
        &root,
        &["remote", "set-url", "origin", &format!("{origin}/gone")],
    );

    let error = create(&Ctx::new(root), local("notes")).unwrap_err();

    assert_eq!(error.code, "repo.seed_push_failed");
    assert!(error.fix_actions.is_empty(), "{error:?}");
}
