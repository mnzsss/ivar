//! Deliver refuses exactly what its preview lists, and says what `--land` pushes.

use camino::Utf8Path;
use predicates::prelude::*;

use super::support::{commit_slice, hall_with_repos, home, isolated_ivar, one_repo_hall, run_ok};
use crate::common::hall_root;

fn feature_with_a_slice(root: &Utf8Path) {
    one_repo_hall(root);
    run_ok(root, &["feature", "create", "ship"]);
    run_ok(root, &["feature", "promote", "ship", "app"]);
    commit_slice(root, "app", "ship", "slice.md");
}

fn approve_plan(root: &Utf8Path) {
    run_ok(root, &["plan", "create", "ship"]);
    for gate in ["requirements", "analysis", "plan"] {
        run_ok(root, &["plan", "approve", "ship", gate]);
    }
    crate::common::record_memory_review(root, "ship");
}

#[test]
fn deliver_refuses_exactly_what_its_preview_lists_as_blocked() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);
    approve_plan(&root);
    std::fs::write(root.join(".ivar/repos/app/ship/wip.md"), "wip\n").unwrap();

    let preview = run_ok(&root, &["feature", "deliver", "ship", "--preview"]);

    let blockers = preview["blockers"].as_array().expect("blockers listed");
    assert!(
        blockers
            .iter()
            .any(|b| b.as_str().unwrap().contains("uncommitted")),
        "the dirty worktree is a blocker: {blockers:?}"
    );
    assert!(
        preview["preview"]["repos"][0]["pending"][0]
            .as_str()
            .unwrap()
            .contains("not pushed"),
        "unpushed work is what deliver delivers, not a blocker: {preview}"
    );
    let fingerprint = preview["preview"]["fingerprint"].as_str().unwrap();
    isolated_ivar(&home(&root))
        .current_dir(&root)
        .args(["feature", "deliver", "ship", "--fingerprint", fingerprint])
        .assert()
        .failure()
        .stderr(predicate::str::contains("uncommitted"));
    let origin = root.parent().unwrap().join("origins/app");
    let branches = std::process::Command::new("git")
        .args(["branch", "--list", "ship"])
        .current_dir(&origin)
        .output()
        .unwrap();
    assert!(
        branches.stdout.is_empty(),
        "a refused delivery pushed nothing"
    );
}

#[test]
fn deliver_lists_a_missing_plan_and_says_to_create_one() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);

    let preview = run_ok(&root, &["feature", "deliver", "ship", "--preview"]);
    let blockers = preview["blockers"].as_array().expect("blockers listed");
    assert!(
        blockers
            .iter()
            .any(|b| b.as_str().unwrap().contains("plan")),
        "the unapproved plan gate is listed: {blockers:?}"
    );

    let fingerprint = preview["preview"]["fingerprint"].as_str().unwrap();
    isolated_ivar(&home(&root))
        .current_dir(&root)
        .args(["feature", "deliver", "ship", "--fingerprint", fingerprint])
        .assert()
        .failure()
        .stderr(predicate::str::contains("ivar plan create ship"));
}

#[test]
fn deliver_land_says_it_pushes_the_default_branch() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);

    isolated_ivar(&home(&root))
        .current_dir(&root)
        .args(["feature", "deliver", "--help"])
        .assert()
        .success()
        .stdout(predicate::str::contains("then push each default"));
    isolated_ivar(&home(&root))
        .current_dir(&root)
        .args(["feature", "deliver", "ship", "--land", "--preview"])
        .assert()
        .success()
        .stdout(predicate::str::contains("then push main to"));
}

/// Runs `calls` (name, arguments) through `ivar graph mcp` started in `cwd`
/// with no session in its environment, as a T3 thread or OMP does when its
/// server started before the session existed. Returns each answer's text.
fn mcp_unbound(cwd: &Utf8Path, calls: &[(&str, serde_json::Value)]) -> Vec<String> {
    let stdin: String = calls
        .iter()
        .enumerate()
        .map(|(i, (name, arguments))| {
            format!(
                "{}\n",
                serde_json::json!({"jsonrpc": "2.0", "id": i + 1, "method": "tools/call",
                    "params": {"name": name, "arguments": arguments}})
            )
        })
        .collect();
    let output = isolated_ivar(&home(cwd))
        .current_dir(cwd)
        .args(["graph", "mcp"])
        .write_stdin(stdin)
        .assert()
        .success()
        .get_output()
        .stdout
        .clone();
    let responses: Vec<serde_json::Value> = String::from_utf8(output)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    (1..=calls.len())
        .map(|id| {
            let response = responses.iter().find(|r| r["id"] == id).unwrap();
            let text = response["result"]["content"][0]["text"].as_str().unwrap();
            assert!(response["result"]["isError"] != true, "{response}");
            text.to_owned()
        })
        .collect()
}

#[test]
fn a_converted_discovery_delivers_after_a_review_confirmed_with_an_explicit_feature() {
    let (_guard, root) = hall_root();
    one_repo_hall(&root);
    let session = run_ok(&root, &["session", "start", "--detached"]);
    let session_id = session["session_id"].as_str().unwrap();
    isolated_ivar(&home(&root))
        .current_dir(session["view_dir"].as_str().unwrap())
        .env("IVAR_SESSION_ID", session_id)
        .args(["discovery", "create", "ship"])
        .assert()
        .success();
    run_ok(&root, &["session", "convert", session_id]);
    run_ok(&root, &["feature", "promote", "ship", "app"]);
    commit_slice(&root, "app", "ship", "slice.md");
    run_ok(&root, &["plan", "create", "ship"]);
    for gate in ["requirements", "analysis", "plan"] {
        run_ok(&root, &["plan", "approve", "ship", gate]);
    }

    let preview = run_ok(&root, &["feature", "deliver", "ship", "--preview"]);
    assert!(
        preview["blockers"].to_string().contains("memory review"),
        "an unreviewed feature is blocked: {preview}"
    );

    let answers = mcp_unbound(
        &root,
        &[
            (
                "memory_query",
                serde_json::json!({"query": "locks", "feature": "ship"}),
            ),
            (
                "memory_write_page",
                serde_json::json!({"kind": "decision", "title": "Locks", "body": "Why.\n", "feature": "ship"}),
            ),
            ("memory_review", serde_json::json!({"feature": "ship"})),
            (
                "memory_review",
                serde_json::json!({"feature": "ship", "confirm": true}),
            ),
        ],
    );
    let report: serde_json::Value = serde_json::from_str(&answers[2]).unwrap();
    assert_eq!(
        report["written"][0]["path"],
        "docs/memory/decision/locks.md"
    );
    assert!(
        !report["gaps"]
            .to_string()
            .contains("analysis_without_query"),
        "{report}"
    );
    let confirmed: serde_json::Value = serde_json::from_str(&answers[3]).unwrap();
    assert_eq!(confirmed["last"]["source_event"], "memory.reviewed");

    let preview = run_ok(&root, &["feature", "deliver", "ship", "--preview"]);
    let fingerprint = preview["preview"]["fingerprint"].as_str().unwrap();
    isolated_ivar(&home(&root))
        .current_dir(&root)
        .args(["feature", "deliver", "ship", "--fingerprint", fingerprint])
        .assert()
        .success();
}

#[test]
fn a_converted_discovery_delivers_after_a_review_confirmed_from_the_cli() {
    let (_guard, root) = hall_root();
    one_repo_hall(&root);
    let session = run_ok(&root, &["session", "start", "--detached"]);
    assert!(
        session["memory_notice"]
            .as_str()
            .unwrap()
            .contains("ivar memory review <feature> --confirm"),
        "{session}"
    );
    let session_id = session["session_id"].as_str().unwrap();
    isolated_ivar(&home(&root))
        .current_dir(session["view_dir"].as_str().unwrap())
        .env("IVAR_SESSION_ID", session_id)
        .args(["discovery", "create", "ship"])
        .assert()
        .success();
    run_ok(&root, &["session", "convert", session_id]);
    run_ok(&root, &["feature", "promote", "ship", "app"]);
    commit_slice(&root, "app", "ship", "slice.md");
    run_ok(&root, &["plan", "create", "ship"]);
    for gate in ["requirements", "analysis", "plan"] {
        run_ok(&root, &["plan", "approve", "ship", gate]);
    }

    let preview = run_ok(&root, &["feature", "deliver", "ship", "--preview"]);
    let blockers = preview["blockers"].to_string();
    assert!(
        blockers.contains("ivar memory review ship --confirm"),
        "an unreviewed feature is blocked, and the blocker names the CLI: {preview}"
    );

    isolated_ivar(&home(&root))
        .current_dir(&root)
        .args(["memory", "review", "ship", "--stale", "p.md=updated"])
        .assert()
        .failure();
    let confirmed = run_ok(&root, &["memory", "review", "ship", "--confirm"]);
    assert_eq!(confirmed["last"]["source_event"], "memory.reviewed");

    let preview = run_ok(&root, &["feature", "deliver", "ship", "--preview"]);
    assert!(
        !preview["blockers"].to_string().contains("memory review"),
        "{preview}"
    );
    let fingerprint = preview["preview"]["fingerprint"].as_str().unwrap();
    isolated_ivar(&home(&root))
        .current_dir(&root)
        .args(["feature", "deliver", "ship", "--fingerprint", fingerprint])
        .assert()
        .success();
}

fn preview(root: &Utf8Path) -> serde_json::Value {
    run_ok(root, &["feature", "deliver", "ship", "--preview"])["preview"].clone()
}

fn packet(version: &str) -> String {
    format!(
        "### Task 1: Ship\n\n**Readers:**\n\n```text\nno readers outside the declared files\n```\n\n- [ ] Verify {version}\n"
    )
}

fn set_checks(root: &Utf8Path, checks: &[&str]) {
    let path = root.join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["repos"][0]["checks"] = serde_json::json!(checks);
    std::fs::write(&path, serde_json::to_string(&manifest).unwrap()).unwrap();
}

#[test]
fn an_unchanged_preview_keeps_its_fingerprint_and_shows_the_revision() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);
    approve_plan(&root);

    let first = preview(&root);
    let second = preview(&root);

    assert_eq!(first["fingerprint"], second["fingerprint"]);
    let sha = first["repos"][0]["source_sha"].as_str().unwrap();
    assert_eq!(sha.len(), 40, "the full SHA is shown: {first}");
    assert!(first["repos"][0]["checks_fingerprint"].is_string());
    assert!(first["plan_identity"].is_string(), "{first}");
}

#[test]
fn amending_the_last_commit_changes_the_source_sha_and_the_fingerprint() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);
    approve_plan(&root);
    let before = preview(&root);

    let worktree = root.join(".ivar/repos/app/ship");
    std::fs::write(worktree.join("slice.md"), "amended\n").unwrap();
    crate::common::git(&worktree, &["add", "slice.md"]);
    crate::common::git(&worktree, &["commit", "--amend", "-m", "ship"]);
    let after = preview(&root);

    assert_ne!(
        before["repos"][0]["source_sha"],
        after["repos"][0]["source_sha"]
    );
    assert_ne!(before["fingerprint"], after["fingerprint"]);
}

#[test]
fn editing_a_packet_and_reapproving_the_plan_changes_the_plan_identity() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);
    approve_plan(&root);
    let before = preview(&root);

    let tasks = root.join(".ivar/features/ship/tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    std::fs::write(tasks.join("01-first.md"), packet("one")).unwrap();
    run_ok(&root, &["plan", "approve", "ship", "plan"]);
    let with_packet = preview(&root);
    std::fs::write(tasks.join("01-first.md"), packet("two")).unwrap();
    run_ok(&root, &["plan", "approve", "ship", "plan"]);
    let edited = preview(&root);

    assert_ne!(before["plan_identity"], with_packet["plan_identity"]);
    assert_ne!(with_packet["plan_identity"], edited["plan_identity"]);
    assert_ne!(with_packet["fingerprint"], edited["fingerprint"]);
}

#[test]
fn a_feature_without_a_plan_previews_a_null_plan_identity() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);

    let preview = preview(&root);

    assert!(preview["plan_identity"].is_null(), "{preview}");
}

#[test]
fn editing_the_checks_in_the_manifest_changes_the_checks_fingerprint() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);
    approve_plan(&root);
    let before = preview(&root);

    set_checks(&root, &["true"]);
    let after = preview(&root);

    assert_ne!(
        before["repos"][0]["checks_fingerprint"],
        after["repos"][0]["checks_fingerprint"]
    );
    assert_ne!(before["fingerprint"], after["fingerprint"]);
}

fn set_checks_of(root: &Utf8Path, index: usize, checks: &[&str]) {
    let path = root.join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["repos"][index]["checks"] = serde_json::json!(checks);
    std::fs::write(&path, serde_json::to_string(&manifest).unwrap()).unwrap();
}

/// `ivar feature deliver <feature> <extra...> --fingerprint <fp> --json`,
/// whatever the exit code, as JSON.
fn apply(root: &Utf8Path, feature: &str, extra: &[&str], fingerprint: &str) -> serde_json::Value {
    let output = isolated_ivar(&home(root))
        .current_dir(root)
        .args(["feature", "deliver", feature])
        .args(extra)
        .args(["--fingerprint", fingerprint, "--json"])
        .output()
        .unwrap();
    serde_json::from_slice(&output.stdout).unwrap_or_else(|e| {
        panic!(
            "no JSON ({e}): {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    })
}

fn preview_of(root: &Utf8Path, feature: &str, extra: &[&str]) -> serde_json::Value {
    let mut args = vec!["feature", "deliver", feature, "--preview"];
    args.extend_from_slice(extra);
    run_ok(root, &args)["preview"].clone()
}

fn origin_tip(root: &Utf8Path, repo: &str, branch: &str) -> String {
    let origin = root.parent().unwrap().join("origins").join(repo);
    let out = std::process::Command::new("git")
        .args([
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ])
        .current_dir(origin)
        .output()
        .unwrap();
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

const DRIFT: &str = "git commit --allow-empty -q -m drift";

#[test]
fn a_push_sends_exactly_the_previewed_revision() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);
    approve_plan(&root);
    let preview = preview_of(&root, "ship", &[]);
    let sha = preview["repos"][0]["source_sha"].as_str().unwrap();

    let applied = apply(&root, "ship", &[], preview["fingerprint"].as_str().unwrap());

    assert_eq!(applied["ok"], true, "{applied}");
    assert_eq!(origin_tip(&root, "app", "ship"), sha);
}

#[test]
fn a_commit_made_during_the_checks_refuses_before_any_push() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);
    approve_plan(&root);
    set_checks(&root, &[DRIFT]);
    let preview = preview_of(&root, "ship", &[]);

    let applied = apply(&root, "ship", &[], preview["fingerprint"].as_str().unwrap());

    assert_eq!(applied["ok"], false, "{applied}");
    assert_eq!(applied["code"], "deliver.evidence_changed", "{applied}");
    assert_eq!(origin_tip(&root, "app", "ship"), "", "nothing was pushed");
}

#[test]
fn a_drift_is_refused_with_only_too() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);
    approve_plan(&root);
    set_checks(&root, &[DRIFT]);
    let preview = preview_of(&root, "ship", &["--only", "app"]);

    let applied = apply(
        &root,
        "ship",
        &["--only", "app"],
        preview["fingerprint"].as_str().unwrap(),
    );

    assert_eq!(applied["code"], "deliver.evidence_changed", "{applied}");
    assert_eq!(origin_tip(&root, "app", "ship"), "");
}

#[test]
fn a_worktree_dirtied_during_the_checks_refuses_before_any_push() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);
    approve_plan(&root);
    set_checks(&root, &["echo wip > wip.txt"]);
    let preview = preview_of(&root, "ship", &[]);

    let applied = apply(&root, "ship", &[], preview["fingerprint"].as_str().unwrap());

    assert_eq!(applied["code"], "deliver.evidence_changed", "{applied}");
    assert!(applied["actual"].as_str().unwrap().contains("uncommitted"));
    assert_eq!(origin_tip(&root, "app", "ship"), "");
}

#[test]
fn a_worktree_moved_to_another_branch_during_the_checks_refuses() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);
    approve_plan(&root);
    set_checks(&root, &["git checkout -q -b elsewhere"]);
    let preview = preview_of(&root, "ship", &[]);

    let applied = apply(&root, "ship", &[], preview["fingerprint"].as_str().unwrap());

    assert_eq!(applied["code"], "deliver.evidence_changed", "{applied}");
    assert!(applied["actual"].as_str().unwrap().contains("elsewhere"));
    assert_eq!(origin_tip(&root, "app", "ship"), "");
}

#[test]
fn a_drift_after_the_first_push_stops_the_rest_and_reports_it() {
    let (_guard, root) = hall_root();
    hall_with_repos(&root, &["api", "web"]);
    run_ok(&root, &["feature", "create", "ship"]);
    for repo in ["api", "web"] {
        run_ok(&root, &["feature", "promote", "ship", repo]);
        commit_slice(&root, repo, "ship", "slice.md");
    }
    approve_plan(&root);
    set_checks_of(&root, 1, &[DRIFT]);
    let preview = preview_of(&root, "ship", &[]);
    let api = preview["repos"][0]["source_sha"].as_str().unwrap();

    let applied = apply(&root, "ship", &[], preview["fingerprint"].as_str().unwrap());

    assert_eq!(
        applied["ok"], true,
        "a partial delivery is reported: {applied}"
    );
    let pushes = applied["pushes"].as_array().unwrap();
    assert_eq!(pushes.len(), 1, "{applied}");
    assert_eq!(pushes[0]["repo"], "api");
    assert_eq!(pushes[0]["ok"], true);
    assert_eq!(origin_tip(&root, "api", "ship"), api);
    assert_eq!(origin_tip(&root, "web", "ship"), "", "web was not pushed");
    let warnings = applied["warnings"].as_array().unwrap();
    let warning = warnings
        .iter()
        .find(|w| w["code"] == "deliver.evidence_changed")
        .unwrap_or_else(|| panic!("{applied}"));
    assert!(warning["what"].as_str().unwrap().contains("--preview"));
}

#[test]
fn a_land_refuses_a_branch_advanced_during_the_checks_and_keeps_the_default() {
    let (_guard, root) = hall_root();
    feature_with_a_slice(&root);
    approve_plan(&root);
    set_checks(&root, &[DRIFT]);
    let before = origin_tip(&root, "app", "main");
    let preview = preview_of(&root, "ship", &["--land"]);

    let applied = apply(
        &root,
        "ship",
        &["--land"],
        preview["fingerprint"].as_str().unwrap(),
    );

    assert_eq!(applied["code"], "deliver.evidence_changed", "{applied}");
    assert_eq!(origin_tip(&root, "app", "main"), before);
    let default = root.join(".ivar/repos/app/main");
    let head = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&default)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8(head.stdout).unwrap().trim(),
        before,
        "the default worktree did not move"
    );
}
