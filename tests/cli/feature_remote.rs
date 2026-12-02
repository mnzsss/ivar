//! `ivar feature push` (and, in `feature_remote_pull.rs`, `feature pull`)
//! end to end: a hall pushed to a bare remote, and the promoted repo `api`
//! with a bare remote of its own. Refusals are asserted by `code` under
//! `--json`: exit `0` clean, `2` refused.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

use crate::common::{declare_repos, git, ivar, seeded_repo};
use crate::hall_sync::hall_with_remote;

pub(crate) const WORKTREE: &str = ".ivar/repos/api/checkout";
const PLAN: &str = "# Checkout\n\n### Wave 1 — Checkout\n";
const PACKET: &str = "### Task 1: Checkout\n\n**Readers:**\n\n```text\nno readers outside the declared files\n```\n\n- [ ] Verify checkout\n";

pub(crate) struct Hall {
    pub(crate) _guard: tempfile::TempDir,
    pub(crate) root: Utf8PathBuf,
    pub(crate) remote: Utf8PathBuf,
    pub(crate) api: Utf8PathBuf,
}

/// `ivar --json <args>` in `root`, exiting with `code`; its JSON.
pub(crate) fn json(root: &Utf8Path, args: &[&str], code: i32) -> Value {
    let assert = ivar()
        .current_dir(root)
        .env_remove("IVAR_SESSION_ID")
        .arg("--json")
        .args(args)
        .assert()
        .code(code);
    serde_json::from_slice(&assert.get_output().stdout).expect("command emits JSON")
}

/// `ivar <args>` in `root`, exiting `0`.
pub(crate) fn ok(root: &Utf8Path, args: &[&str]) {
    ivar()
        .current_dir(root)
        .env_remove("IVAR_SESSION_ID")
        .args(args)
        .assert()
        .code(0);
}

pub(crate) fn out(cwd: &Utf8Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?} failed in {cwd}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// The sha `refname` names in the bare repository `git_dir`, if any.
pub(crate) fn remote_ref(git_dir: &Utf8Path, refname: &str) -> Option<String> {
    let output = std::process::Command::new("git")
        .args([
            "--git-dir",
            git_dir.as_str(),
            "rev-parse",
            "--verify",
            "--quiet",
            refname,
        ])
        .output()
        .unwrap();
    output
        .status
        .success()
        .then(|| String::from_utf8(output.stdout).unwrap().trim().to_owned())
}

/// Commit `file` on the feature branch of hall `root`; the new tip.
pub(crate) fn commit_work(root: &Utf8Path, file: &str) -> String {
    let worktree = root.join(WORKTREE);
    std::fs::write(worktree.join(file), "work\n").unwrap();
    git(&worktree, &["add", file]);
    git(&worktree, &["commit", "-m", file]);
    out(&worktree, &["rev-parse", "HEAD"])
}

/// Hall A: pushed to its remote, declaring `api`, synced, with `api`
/// promoted into `checkout` and one commit on the feature branch.
pub(crate) fn hall_a() -> Hall {
    let (guard, root, remote) = hall_with_remote();
    let base = root.parent().unwrap().to_owned();
    let seed = seeded_repo(&base.join("seed/api"), "main");
    let api = base.join("api.git");
    git(&base, &["clone", "--bare", seed.as_str(), api.as_str()]);
    declare_repos(&root, &[("api", &api, "main")]);
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "-m", "declare api"]);
    git(&root, &["push", "origin", "main"]);
    ok(&root, &["sync"]);
    ok(&root, &["feature", "create", "checkout"]);
    ok(&root, &["feature", "promote", "checkout", "api"]);
    commit_work(&root, "work.md");
    Hall {
        _guard: guard,
        root,
        remote,
        api,
    }
}

/// An approved plan and an active run on `checkout`.
pub(crate) fn start_run(root: &Utf8Path) {
    ok(root, &["session", "start", "checkout", "--detached"]);
    ok(
        root,
        &["plan", "create", "checkout", "requirements", "plan"],
    );
    let dir = root.join(".ivar/features/checkout");
    std::fs::write(
        dir.join("requirements.md"),
        "# Requirements\nShip checkout.\n",
    )
    .unwrap();
    std::fs::write(dir.join("plan.md"), PLAN).unwrap();
    std::fs::create_dir_all(dir.join("tasks")).unwrap();
    std::fs::write(dir.join("tasks/01-item.md"), PACKET).unwrap();
    ok(root, &["plan", "approve", "checkout", "requirements"]);
    ok(root, &["plan", "approve", "checkout", "plan"]);
    ok(root, &["feature", "execute", "start", "checkout"]);
}

#[test]
fn push_sends_the_branch_then_the_snapshot_and_records_both() {
    let a = hall_a();
    let main_before = remote_ref(&a.remote, "refs/heads/main");
    let planted = a.root.join(".ivar/features/checkout/sessions/x/state.json");
    std::fs::create_dir_all(planted.parent().unwrap()).unwrap();
    std::fs::write(&planted, "local\n").unwrap();

    let pushed = json(&a.root, &["feature", "push", "checkout"], 0);

    let tip = out(&a.root.join(WORKTREE), &["rev-parse", "HEAD"]);
    let snapshot = pushed["snapshot"].as_str().unwrap();
    assert_eq!(
        remote_ref(&a.api, "refs/heads/checkout").as_deref(),
        Some(tip.as_str())
    );
    assert_eq!(
        remote_ref(&a.remote, "refs/ivar/features/checkout").as_deref(),
        Some(snapshot)
    );
    assert_eq!(remote_ref(&a.remote, "refs/heads/main"), main_before);
    assert_eq!(pushed["snapshot_created"], true);
    assert_eq!(pushed["branches"][0]["repo"], "api");
    assert_eq!(pushed["branches"][0]["pushed"], true);
    assert_eq!(pushed["run_active"], false);
    let tree = out(
        &a.root,
        &[
            "--git-dir",
            a.remote.as_str(),
            "ls-tree",
            "-r",
            "--name-only",
            snapshot,
        ],
    );
    assert!(tree.lines().any(|path| path == "feature.json"), "{tree}");
    assert!(
        !tree
            .lines()
            .any(|path| path.starts_with("sessions/") || path == "remote.json"),
        "{tree}"
    );
    let record: Value = serde_json::from_str(
        &std::fs::read_to_string(a.root.join(".ivar/features/checkout/remote.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(record["snapshot"], snapshot);
    assert_eq!(record["branches"]["api"], tip.as_str());
    assert_eq!(
        record["tree"].as_str(),
        Some(out(&a.root, &["rev-parse", &format!("{snapshot}^{{tree}}")]).as_str()),
        "the recorded tree is the pushed one"
    );
}

#[test]
fn an_unchanged_push_creates_no_snapshot_and_an_edit_chains_one() {
    let a = hall_a();
    let first = json(&a.root, &["feature", "push", "checkout"], 0);

    let again = json(&a.root, &["feature", "push", "checkout"], 0);
    assert_eq!(again["snapshot"], first["snapshot"]);
    assert_eq!(again["snapshot_created"], false);
    assert_eq!(again["branches"][0]["pushed"], false);

    std::fs::write(
        a.root.join(".ivar/features/checkout/plan.md"),
        "# Plan, edited\n",
    )
    .unwrap();
    let edited = json(&a.root, &["feature", "push", "checkout"], 0);
    let next = edited["snapshot"].as_str().unwrap();
    assert_ne!(edited["snapshot"], first["snapshot"]);
    assert_eq!(
        remote_ref(&a.remote, &format!("{next}^")).as_deref(),
        first["snapshot"].as_str()
    );
}

#[test]
fn a_dirty_worktree_is_refused_and_nothing_is_pushed() {
    let a = hall_a();
    std::fs::write(a.root.join(WORKTREE).join("scratch.md"), "wip\n").unwrap();

    let refused = json(&a.root, &["feature", "push", "checkout"], 2);

    assert_eq!(refused["code"], "feature.push_dirty");
    assert!(
        refused["what"].as_str().unwrap().contains("api"),
        "{refused}"
    );
    assert_eq!(remote_ref(&a.api, "refs/heads/checkout"), None);
    assert_eq!(remote_ref(&a.remote, "refs/ivar/features/checkout"), None);
}

#[test]
fn a_moved_snapshot_ref_is_refused_and_force_replaces_it() {
    let a = hall_a();
    json(&a.root, &["feature", "push", "checkout"], 0);
    let main = remote_ref(&a.remote, "refs/heads/main").unwrap();
    out(
        &a.root,
        &[
            "--git-dir",
            a.remote.as_str(),
            "update-ref",
            "refs/ivar/features/checkout",
            &main,
        ],
    );

    let refused = json(&a.root, &["feature", "push", "checkout"], 2);
    assert_eq!(refused["code"], "feature.push_remote_moved");
    assert!(
        refused["what"]
            .as_str()
            .unwrap()
            .contains("refs/ivar/features/checkout"),
        "{refused}"
    );
    assert_eq!(
        remote_ref(&a.remote, "refs/ivar/features/checkout"),
        Some(main)
    );

    let forced = json(&a.root, &["feature", "push", "checkout", "--force"], 0);
    assert_eq!(
        remote_ref(&a.remote, "refs/ivar/features/checkout").as_deref(),
        forced["snapshot"].as_str()
    );
}

#[test]
fn a_moved_remote_branch_is_refused_and_force_replaces_it() {
    let a = hall_a();
    json(&a.root, &["feature", "push", "checkout"], 0);
    let tip = out(&a.root.join(WORKTREE), &["rev-parse", "HEAD"]);
    let main = remote_ref(&a.api, "refs/heads/main").unwrap();
    out(
        &a.root,
        &[
            "--git-dir",
            a.api.as_str(),
            "update-ref",
            "refs/heads/checkout",
            &main,
        ],
    );

    let refused = json(&a.root, &["feature", "push", "checkout"], 2);
    assert_eq!(refused["code"], "feature.push_remote_moved");
    assert!(
        refused["what"].as_str().unwrap().contains("api"),
        "{refused}"
    );

    json(&a.root, &["feature", "push", "checkout", "--force"], 0);
    assert_eq!(remote_ref(&a.api, "refs/heads/checkout"), Some(tip));
}

#[test]
fn an_unrecorded_remote_branch_that_is_not_an_ancestor_is_refused_as_moved() {
    let a = hall_a();
    let tip = out(&a.root.join(WORKTREE), &["rev-parse", "HEAD"]);
    // Another machine's branch, never pushed or pulled here: a root commit
    // the local tip does not contain, and no `remote.json` on this hall.
    let tree = out(
        &a.root,
        &["--git-dir", a.api.as_str(), "rev-parse", "main^{tree}"],
    );
    let other = out(
        &a.root,
        &[
            "-c",
            "user.name=other machine",
            "-c",
            "user.email=other@ivar.invalid",
            "--git-dir",
            a.api.as_str(),
            "commit-tree",
            &tree,
            "-m",
            "other machine",
        ],
    );
    out(
        &a.root,
        &[
            "--git-dir",
            a.api.as_str(),
            "update-ref",
            "refs/heads/checkout",
            &other,
        ],
    );

    let refused = json(&a.root, &["feature", "push", "checkout"], 2);
    assert_eq!(refused["code"], "feature.push_remote_moved");
    let what = refused["what"].as_str().unwrap();
    assert!(what.contains("api"), "{refused}");
    // The bare lacks `other`, so git could not compare: its sentence shows.
    assert!(what.contains("could not compare"), "{refused}");
    assert!(what.contains(&other), "{refused}");
    assert_eq!(refused["fix_actions"][0]["code"], "feature.pull_first");
    assert_eq!(remote_ref(&a.api, "refs/heads/checkout"), Some(other));
    assert_eq!(remote_ref(&a.remote, "refs/ivar/features/checkout"), None);

    json(&a.root, &["feature", "push", "checkout", "--force"], 0);
    assert_eq!(remote_ref(&a.api, "refs/heads/checkout"), Some(tip));
}

#[test]
fn a_hall_without_upstream_is_refused() {
    let a = hall_a();
    git(&a.root, &["branch", "--unset-upstream"]);

    let refused = json(&a.root, &["feature", "push", "checkout"], 2);

    assert_eq!(refused["code"], "feature.remote_absent");
    assert_eq!(remote_ref(&a.api, "refs/heads/checkout"), None);
}

#[test]
fn a_feature_without_promoted_repos_pushes_only_its_snapshot() {
    let a = hall_a();
    ok(&a.root, &["feature", "create", "empty"]);

    let pushed = json(&a.root, &["feature", "push", "empty"], 0);

    assert_eq!(pushed["branches"], serde_json::json!([]));
    assert_eq!(
        remote_ref(&a.remote, "refs/ivar/features/empty").as_deref(),
        pushed["snapshot"].as_str()
    );
}

#[test]
fn a_rerun_after_a_branch_only_push_completes_it() {
    let a = hall_a();
    json(&a.root, &["feature", "push", "checkout"], 0);
    let tip = commit_work(&a.root, "more.md");
    // What an interrupted push leaves: the branch landed, the record did not.
    out(&a.root.join(WORKTREE), &["push", "origin", "checkout"]);

    let pushed = json(&a.root, &["feature", "push", "checkout"], 0);

    assert_eq!(pushed["branches"][0]["pushed"], false);
    assert_eq!(pushed["branches"][0]["sha"], tip.as_str());
    let record: Value = serde_json::from_str(
        &std::fs::read_to_string(a.root.join(".ivar/features/checkout/remote.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(record["branches"]["api"], tip.as_str());
}

#[test]
fn a_push_with_an_active_run_says_how_to_resume_it_elsewhere() {
    let a = hall_a();
    start_run(&a.root);

    let pushed = json(&a.root, &["feature", "push", "checkout"], 0);
    assert_eq!(pushed["run_active"], true);

    let human = ivar()
        .current_dir(&a.root)
        .env_remove("IVAR_SESSION_ID")
        .args(["feature", "push", "checkout"])
        .assert()
        .code(0);
    let text = String::from_utf8_lossy(&human.get_output().stdout).into_owned();
    assert!(text.contains("ivar feature pull checkout"), "{text}");
    assert!(
        text.contains("ivar feature execute start checkout --resume"),
        "{text}"
    );
}
