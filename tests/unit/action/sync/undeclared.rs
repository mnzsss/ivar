//! Undeclared clone safety, using only local origins.

use super::*;
use crate::domain::feature::Feature;
use crate::domain::name::{FeatureName, SessionId};
use crate::domain::session::SessionState;
use crate::git::Git as _;
use crate::store::graph::db::GraphDb;
use crate::test_support::git;

fn dropped_repo() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_with(&[("api", "main")]);
    sync(&Ctx::new(root.clone()), &SyncInput::default()).unwrap();
    let layout = Layout::at(&root);
    let manifest = read_manifest(&layout).unwrap();
    let updated = manifest
        .with_repo_removed(&RepoName::new("api").unwrap())
        .unwrap();
    Manifest::write(&layout, &updated).unwrap();
    (guard, root)
}

fn run_sync(root: &Utf8Path) -> Report<SyncOutcome> {
    sync(&Ctx::new(root.to_path_buf()), &SyncInput::default()).unwrap()
}

fn kept(root: &Utf8Path, reason: &str, advisory: bool) {
    let report = run_sync(root);
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.code == "sync.undeclared_repo_kept")
        .unwrap_or_else(|| panic!("expected blocker {reason}: {:?}", report.warnings));
    assert_eq!(warning.subject, "repo api");
    assert!(warning.what.contains(reason), "{}", warning.what);
    assert!(warning.what.contains("ivar cleanup"));
    assert_eq!(warning.is_advisory(), advisory);
    assert_eq!(report.is_clean(), advisory, "{:?}", report.warnings);
    assert!(root.join(".ivar/repos/api").exists());
}

fn linked_view(root: &Utf8Path, feature: Option<&FeatureName>) -> Utf8PathBuf {
    let layout = Layout::at(root);
    let id = SessionId::new("9a8b7c6d-5e4f-4a3b-9c2d-1e0f1a2b3c4d").unwrap();
    let view = feature.map_or_else(
        || layout.discovery_session(&id),
        |feature| layout.feature_session(feature, &id),
    );
    fs::ensure_dir(&view.join("repos")).unwrap();
    for link in [view.join("api"), view.join("repos/api")] {
        fs::create_symlink(&root.join(".ivar/repos/api/main"), &link).unwrap();
    }
    view
}

#[test]
fn removes_clean_pushed_clone_dead_view_links_and_graph_rows_once() {
    let (_guard, root) = dropped_repo();
    let view = linked_view(&root, None);
    std::fs::write(view.join("state.json"), "unreadable session record").unwrap();
    let db_path = root.join(".ivar/graph.db");
    GraphDb::open(db_path.as_std_path())
        .unwrap()
        .insert_repo(
            "api",
            root.join(".ivar/repos/api/main").as_str(),
            "main",
            None,
        )
        .unwrap();

    let report = run_sync(&root);
    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(
        entry(&report.value, "repo api", ".ivar/repos/api/").change,
        Change::Removed
    );
    assert!(!root.join(".ivar/repos/api").exists());
    for link in [view.join("api"), view.join("repos/api")] {
        assert!(std::fs::symlink_metadata(link).is_err());
    }
    assert!(
        GraphDb::open_read_only(db_path.as_std_path())
            .unwrap()
            .get_repo("api")
            .unwrap()
            .is_none()
    );

    let again = run_sync(&root);
    assert!(
        again
            .value
            .entries
            .iter()
            .all(|entry| entry.surface != "repo api")
    );
    assert!(
        again
            .warnings
            .iter()
            .all(|warning| warning.subject != "repo api")
    );
}

#[test]
fn keeps_modified_worktree() {
    let (_guard, root) = dropped_repo();
    std::fs::write(root.join(".ivar/repos/api/main/README.md"), "local edit").unwrap();
    kept(&root, "uncommitted or untracked", false);
}

#[test]
fn keeps_untracked_worktree_files_even_when_git_config_hides_them() {
    let (_guard, root) = dropped_repo();
    let tree = root.join(".ivar/repos/api/main");
    git(&tree, &["config", "status.showUntrackedFiles", "no"]);
    std::fs::write(tree.join("untracked"), "local edit").unwrap();
    kept(&root, "uncommitted or untracked", false);
}

#[test]
fn keeps_edits_hidden_by_index_flags() {
    for flag in ["--assume-unchanged", "--skip-worktree"] {
        let (_guard, root) = dropped_repo();
        let tree = root.join(".ivar/repos/api/main");
        git(&tree, &["update-index", flag, "README.md"]);
        std::fs::write(tree.join("README.md"), "hidden local edit").unwrap();
        assert!(!crate::git::System.worktree_dirty(&tree).unwrap());
        kept(&root, "assume-unchanged or skip-worktree", false);
    }
}

#[test]
fn keeps_stashed_work() {
    let (_guard, root) = dropped_repo();
    let tree = root.join(".ivar/repos/api/main");
    std::fs::write(tree.join("README.md"), "local edit").unwrap();
    git(&tree, &["stash"]);
    kept(&root, "stash exists", false);
}

#[test]
fn keeps_local_branch_tip_missing_from_origin() {
    let (_guard, root) = dropped_repo();
    git(
        &root.join(".ivar/repos/api/main"),
        &["commit", "--allow-empty", "-m", "local"],
    );
    kept(&root, "branch `main` has a commit not proven", false);
}

#[test]
fn keeps_clone_when_only_origin_is_gone_without_failing_sync() {
    let (_guard, root) = dropped_repo();
    let bare = root.join(".ivar/repos/api/.bare");
    git(
        &bare,
        &["update-ref", "refs/remotes/origin/main", "refs/heads/main"],
    );
    fs::remove_path(&root.parent().unwrap().join("origins/api")).unwrap();
    // An unavailable origin alone is advisory. A second blocker still exits 1.
    kept(&root, "origin did not respond", true);
    std::fs::write(root.join(".ivar/repos/api/main/untracked"), "local").unwrap();
    kept(&root, "origin did not respond", false);
}

#[test]
fn keeps_promoted_clone() {
    let (_guard, root) = dropped_repo();
    let mut feature = Feature::new(
        FeatureName::new("checkout").unwrap(),
        BranchName::new("checkout").unwrap(),
    );
    feature.promote(RepoName::new("api").unwrap());
    let layout = Layout::at(&root);
    feature.write(&layout).unwrap();
    let record = layout.feature_dir(&feature.name).join("feature.json");
    let mut old: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&record).unwrap()).unwrap();
    old["version"] = serde_json::json!(2);
    let old = serde_json::to_vec(&old).unwrap();
    std::fs::write(&record, &old).unwrap();

    kept(&root, "promoted into feature `checkout`", false);
    assert_eq!(std::fs::read(record).unwrap(), old);
}

#[test]
fn keeps_clone_referenced_by_live_view() {
    let (_guard, root) = dropped_repo();
    let view = linked_view(&root, None);
    SessionState::new(Provider::ClaudeCode, "2026-12-30T00:00:00Z")
        .write(&view)
        .unwrap();
    kept(&root, &format!("live session view dir `{view}`"), false);
}

#[test]
fn keeps_clone_referenced_by_dead_view_during_conversion() {
    let (_guard, root) = dropped_repo();
    let feature = FeatureName::new("checkout").unwrap();
    let view = linked_view(&root, Some(&feature));
    std::fs::write(
        Layout::at(&root).feature_dir(&feature).join(".converting"),
        "",
    )
    .unwrap();
    kept(
        &root,
        &format!("session view dir `{view}` has pending conversion"),
        false,
    );
}

#[test]
fn keeps_unpushed_detached_head() {
    let (_guard, root) = dropped_repo();
    let tree = root.join(".ivar/repos/api/main");
    git(&tree, &["switch", "--detach"]);
    git(&tree, &["commit", "--allow-empty", "-m", "detached"]);
    kept(&root, "detached worktree", false);
}

#[test]
fn keeps_tag_whose_commit_is_absent_from_origin() {
    let (_guard, root) = dropped_repo();
    let tree = root.join(".ivar/repos/api/main");
    git(&tree, &["commit", "--allow-empty", "-m", "tagged"]);
    git(&tree, &["tag", "-a", "local-only", "-m", "local"]);
    git(&tree, &["reset", "--hard", "HEAD^"]);
    kept(
        &root,
        "tag `refs/tags/local-only` has an object ID not backed up",
        false,
    );
}

#[test]
fn requires_the_exact_annotated_tag_even_when_its_commit_is_on_origin() {
    let (_guard, root) = dropped_repo();
    let tree = root.join(".ivar/repos/api/main");
    git(&tree, &["tag", "-a", "release", "-m", "origin annotation"]);
    git(&tree, &["push", "origin", "refs/tags/release"]);
    git(
        &tree,
        &["tag", "-f", "-a", "release", "-m", "local annotation"],
    );
    git(
        &tree,
        &["tag", "-a", "unpublished", "-m", "local-only annotation"],
    );

    kept(
        &root,
        "tag `refs/tags/release` has an object ID not backed up",
        false,
    );
    kept(
        &root,
        "tag `refs/tags/unpublished` has an object ID not backed up",
        false,
    );

    git(&tree, &["tag", "-d", "unpublished"]);
    git(
        &tree,
        &["fetch", "origin", "+refs/tags/release:refs/tags/release"],
    );
    assert!(run_sync(&root).is_clean());
    assert!(!tree.exists());
}

#[cfg(unix)]
#[test]
fn keeps_clone_when_tag_names_cannot_be_decoded_losslessly() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let (_guard, root) = dropped_repo();
    let repo = root.join(".ivar/repos/api");
    let bare = repo.join(".bare");
    let origin = root.parent().unwrap().join("origins/api");
    let update_tag = |dir: &Utf8Path, name: &[u8]| {
        assert!(
            std::process::Command::new("git")
                .current_dir(dir)
                .args(["update-ref"])
                .arg(OsStr::from_bytes(name))
                .arg("refs/heads/main")
                .status()
                .unwrap()
                .success()
        );
    };
    update_tag(&bare, b"refs/tags/release-\xff");
    kept(&root, "ref listing is not valid UTF-8", false);

    update_tag(&origin, b"refs/tags/release-\xfe");
    kept(&root, "ref listing is not valid UTF-8", false);

    // The remote listing alone must also fail closed.
    assert!(
        std::process::Command::new("git")
            .current_dir(&bare)
            .args(["update-ref", "-d"])
            .arg(OsStr::from_bytes(b"refs/tags/release-\xff"))
            .status()
            .unwrap()
            .success()
    );
    kept(&root, "ref listing is not valid UTF-8", false);
}

#[test]
fn keeps_clone_while_graph_index_is_locked() {
    let (_guard, root) = dropped_repo();
    let layout = Layout::at(&root);
    GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    let lock = crate::action::graph::lock_index(&layout).unwrap();

    let tree = root.join(".ivar/repos/api/main");
    let warnings = std::thread::scope(|scope| {
        let (send, receive) = std::sync::mpsc::channel();
        let layout = &layout;
        scope.spawn(move || {
            let manifest = read_manifest(layout).unwrap();
            let mut warnings = Vec::new();
            crate::action::sync::undeclared::reconcile_undeclared(
                &crate::git::System,
                layout,
                &manifest,
                &mut Vec::new(),
                &mut warnings,
            );
            send.send(warnings).unwrap();
        });
        let warnings = receive.recv_timeout(std::time::Duration::from_secs(10));
        let edit = std::fs::write(tree.join("README.md"), "edited while indexing");
        drop(lock);
        edit.unwrap();
        warnings.expect("repo reconciliation should return while the graph index is locked")
    });

    assert!(warnings.iter().any(|warning| {
        warning.code == "sync.undeclared_repo_kept"
            && warning.what.contains("using the graph index")
    }));
    assert!(tree.is_dir());
    kept(&root, "uncommitted or untracked", false);
}

#[cfg(unix)]
#[test]
fn keeps_worktree_edited_during_the_origin_query() {
    let (_guard, root) = dropped_repo();
    let repo = root.join(".ivar/repos/api");
    let script = root.join("origin-upload-pack");
    crate::test_support::write_executable(
        &script,
        "#!/bin/sh\nprintf 'edit during query' > \"$1\"\nexec git upload-pack \"$2\"\n",
    );
    let url = format!(
        "ext::{} {} {}",
        script,
        repo.join("main/README.md"),
        root.parent().unwrap().join("origins/api"),
    );
    let bare = repo.join(".bare");
    git(&bare, &["config", "protocol.ext.allow", "always"]);
    git(&bare, &["remote", "set-url", "origin", &url]);

    kept(&root, "uncommitted or untracked", false);
}

#[test]
fn keeps_clone_while_an_ivar_operation_is_acquiring_repo_state() {
    let (_guard, root) = dropped_repo();
    let lock = crate::action::repo::lock_store(&Layout::at(&root)).unwrap();
    let report = run_sync(&root);
    assert!(report.warnings.iter().any(|warning| {
        warning.code == "sync.undeclared_repo_kept"
            && warning.what.contains("another ivar operation")
    }));
    assert!(root.join(".ivar/repos/api").is_dir());
    drop(lock);

    assert!(run_sync(&root).is_clean());
    assert!(!root.join(".ivar/repos/api").exists());
}

#[test]
fn keeps_unregistered_checkout() {
    let (_guard, root) = dropped_repo();
    let stray = root.join(".ivar/repos/api/stray");
    git(
        &root,
        &[
            "clone",
            root.parent().unwrap().join("origins/api").as_str(),
            stray.as_str(),
        ],
    );
    kept(&root, &format!("unregistered path `{stray}`"), false);
}

#[test]
fn keeps_clone_with_registered_external_worktree() {
    let (_guard, root) = dropped_repo();
    let external = root.join("external");
    crate::git::System
        .add_detached_worktree(&root.join(".ivar/repos/api/.bare"), &external, "main")
        .unwrap();
    kept(&root, &format!("worktree `{external}` is outside"), false);
}

#[test]
fn keeps_bare_with_no_local_branches() {
    let (_guard, root) = dropped_repo();
    let tree = root.join(".ivar/repos/api/main");
    // An in-progress repo add can have a store but no local branches yet.
    git(&tree, &["switch", "--detach"]);
    git(
        &root.join(".ivar/repos/api/.bare"),
        &["update-ref", "-d", "refs/heads/main"],
    );
    kept(&root, "bare clone has no local branches", false);
}

#[test]
fn removes_empty_store_and_ignores_loose_files_and_symlinks() {
    let (_guard, root) = hall_with(&[]);
    let dir = root.join(".ivar/repos");
    fs::ensure_dir(&dir.join("api")).unwrap();
    std::fs::write(dir.join(".DS_Store"), "").unwrap();
    let target = root.join("external");
    fs::ensure_dir(&target).unwrap();
    fs::create_symlink(&target, &dir.join("linked")).unwrap();

    let report = run_sync(&root);
    assert!(report.is_clean(), "{:?}", report.warnings);
    assert_eq!(
        entry(&report.value, "repo api", ".ivar/repos/api/").change,
        Change::Removed
    );
    assert!(!dir.join("api").exists());
    assert!(dir.join(".DS_Store").is_file());
    assert!(dir.join("linked").is_symlink());
    assert!(target.is_dir());
}

#[test]
fn keeps_empty_store_and_links_when_referenced_by_a_live_session() {
    let (_guard, root) = hall_with(&[]);
    fs::ensure_dir(&root.join(".ivar/repos/api")).unwrap();
    let view = linked_view(&root, None);
    SessionState::new(Provider::ClaudeCode, "2026-12-30T00:00:00Z")
        .write(&view)
        .unwrap();

    kept(&root, "referenced by live session", false);
    assert!(view.join("api").is_symlink());
    assert!(view.join("repos/api").is_symlink());
}

#[test]
fn ignores_git_ignored_files_when_retiring_a_clone() {
    let (_guard, root) = dropped_repo();
    let repo = root.join(".ivar/repos/api");
    // Like old-default retirement, ignored build artifacts are disposable.
    std::fs::write(repo.join(".bare/info/exclude"), "build.out\n").unwrap();
    std::fs::write(repo.join("main/build.out"), "scratch").unwrap();
    let report = run_sync(&root);
    assert!(report.is_clean(), "{:?}", report.warnings);
    assert!(!repo.exists());
}

#[cfg(unix)]
#[test]
fn keeps_clone_with_a_branch_name_git_cannot_decode() {
    use std::os::unix::ffi::OsStringExt;

    let (_guard, root) = dropped_repo();
    let bare = root.join(".ivar/repos/api/.bare");
    let head = crate::git::System
        .revision_commit(&bare, "refs/heads/main")
        .unwrap();
    let odd = std::ffi::OsString::from_vec(b"local-\xff".to_vec());
    std::fs::write(
        bare.join("refs/heads").as_std_path().join(odd),
        format!("{head}\n"),
    )
    .unwrap();

    kept(&root, "cannot check local branches", false);
}
