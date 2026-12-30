//! A feature in a three-repo hall that touches two of them.

use super::support::{commit_slice, hall_with_repos, run_ok};
use crate::common::hall_root;

#[test]
fn the_multi_repo_persona_delivers_only_the_repos_it_touched() {
    let (_guard, root) = hall_root();
    hall_with_repos(&root, &["api", "web", "docs"]);
    run_ok(&root, &["feature", "create", "checkout"]);
    for repo in ["api", "web"] {
        run_ok(&root, &["feature", "promote", "checkout", repo]);
        commit_slice(&root, repo, "checkout", "checkout.txt");
    }
    run_ok(&root, &["plan", "create", "checkout", "plan"]);
    run_ok(&root, &["plan", "approve", "checkout", "plan"]);

    let preview = run_ok(&root, &["feature", "deliver", "checkout", "--preview"]);
    let mut repos: Vec<&str> = preview["preview"]["repos"]
        .as_array()
        .unwrap()
        .iter()
        .map(|repo| repo["repo"].as_str().unwrap())
        .collect();
    repos.sort_unstable();
    assert_eq!(repos, ["api", "web"], "{preview}");
}

#[test]
fn sync_reconciles_a_repo_dropped_from_the_shared_manifest() {
    use super::support::{home, isolated_ivar};
    use crate::common::declare_repos;

    let (_guard, root) = hall_root();
    hall_with_repos(&root, &["api", "web", "docs"]);
    declare_repos(
        &root,
        &[("web", &super::support::origin_path(&root, "web"), "main")],
    );

    // One removed repo is backed up. The other has an unavailable origin.
    std::fs::remove_dir_all(super::support::origin_path(&root, "docs")).unwrap();
    let run = || {
        isolated_ivar(&home(&root))
            .current_dir(&root)
            .args(["sync", "--json"])
            .output()
            .unwrap()
    };
    let report = run();
    assert_eq!(report.status.code(), Some(0), "{:?}", report);
    assert!(!root.join(".ivar/repos/api").is_dir());
    assert!(root.join(".ivar/repos/docs").is_dir());
    assert!(root.join(".ivar/repos/web").is_dir());

    std::fs::write(root.join(".ivar/repos/docs/main/untracked"), "local work").unwrap();
    let report = run();
    assert_eq!(report.status.code(), Some(1), "{:?}", report);
    assert!(root.join(".ivar/repos/docs/main/untracked").is_file());
}
