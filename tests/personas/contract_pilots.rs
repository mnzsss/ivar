//! Two reproducible pilots of cross-repo contract verification, built only
//! from local stand-ins: Git origins in a tempdir, shell stubs for binaries,
//! no network and no other repository.
//!
//! Pilot 1 compares one documentation file against a `released` and a
//! `candidate` binary. Pilot 2 breaks a client by changing an API.

use camino::Utf8Path;

use super::support::{commit_slice, hall_with_repos, home, isolated_ivar, run_ok};
use crate::common::{git, hall_root};

const HEADER: &str = "#!/usr/bin/env bash\n# description: Check a contract pilot.\n# usage: pilot.sh <producer> <consumer> <producer-sha> <consumer-sha>\n";

/// Pilot 1: the documented commands must work on both binaries.
const BINARY_SCRIPT: &str = r#"set -u
producer="$1"; consumer="$2"
passed() {
  local bin="$1"
  while IFS='|' read -r args want; do
    [ "$(bash "$bin" $args 2>/dev/null)" = "$want" ] || return 1
  done < "$consumer/docs/commands.txt"
}
sum() { sha256sum "$1" | cut -d' ' -f1; }
verdict() { if passed "$1"; then echo true; else echo false; fi; }
released="$producer/bin/released"; candidate="$producer/bin/candidate"
printf '{"version":1,"artifacts":[{"role":"released","sha256":"%s","passed":%s},{"role":"candidate","sha256":"%s","passed":%s}]}\n' \
  "$(sum "$released")" "$(verdict "$released")" "$(sum "$candidate")" "$(verdict "$candidate")"
[ "$(verdict "$released")" = true ] && [ "$(verdict "$candidate")" = true ]
"#;

/// Pilot 2: every field the client reads must exist in the API schema.
const API_SCRIPT: &str = r#"set -u
producer="$1"; consumer="$2"
while read -r field; do
  grep -qx "$field" "$producer/api/fields.txt" || { echo "missing $field" >&2; exit 1; }
done < "$consumer/client/used.txt"
"#;

fn write(path: &Utf8Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// Commit `files` (repo-relative path, text) in the feature worktree.
fn commit_files(root: &Utf8Path, repo: &str, feature: &str, files: &[(&str, &str)]) {
    let worktree = root.join(".ivar/repos").join(repo).join(feature);
    for (path, text) in files {
        write(&worktree.join(path), text);
        git(&worktree, &["add", path]);
    }
    git(&worktree, &["commit", "-m", "change"]);
}

/// A hall with `api` (producer) and `web` (consumer), a contract over
/// `producer_path` and `consumer_path`, its decision page and its script,
/// all approved. Both repos are promoted into feature `ship`.
fn contract_hall(root: &Utf8Path, script: &str, producer_path: &str, consumer_path: &str) {
    hall_with_repos(root, &["api", "web"]);
    write(
        &root.join("docs/memory/decision/pilot-contract.md"),
        "# Pilot contract\n\nThe producer and the consumer keep agreeing.\n",
    );
    write(
        &root.join(".ivar/scripts/pilot.sh"),
        &format!("{HEADER}{script}"),
    );
    write(
        &root.join("ivar.contracts.json"),
        &serde_json::json!({
            "version": 1,
            "contracts": [{
                "id": "pilot",
                "decision": "pilot-contract",
                "producer": {"repo": "api", "paths": [producer_path]},
                "consumer": {"repo": "web", "paths": [consumer_path]},
                "script": "pilot.sh",
            }],
        })
        .to_string(),
    );
    for path in ["ivar.contracts.json", ".ivar/scripts/pilot.sh"] {
        run_ok(root, &["script", "approve", path]);
    }
    run_ok(root, &["feature", "create", "ship"]);
    for repo in ["api", "web"] {
        run_ok(root, &["feature", "promote", "ship", repo]);
    }
}

fn approve_plan(root: &Utf8Path) {
    run_ok(root, &["plan", "create", "ship"]);
    for gate in ["requirements", "analysis", "plan"] {
        run_ok(root, &["plan", "approve", "ship", gate]);
    }
    crate::common::record_memory_review(root, "ship");
}

fn fingerprint(root: &Utf8Path) -> (String, serde_json::Value) {
    let preview = run_ok(root, &["feature", "deliver", "ship", "--preview"]);
    let fingerprint = preview["preview"]["fingerprint"]
        .as_str()
        .unwrap()
        .to_owned();
    (fingerprint, preview)
}

fn deliver(root: &Utf8Path, fingerprint: &str) -> std::process::Output {
    isolated_ivar(&home(root))
        .current_dir(root)
        .args([
            "feature",
            "deliver",
            "ship",
            "--fingerprint",
            fingerprint,
            "--json",
        ])
        .output()
        .unwrap()
}

fn origin_has_branch(root: &Utf8Path, repo: &str) -> bool {
    let origin = root.parent().unwrap().join("origins").join(repo);
    !std::process::Command::new("git")
        .args(["branch", "--list", "ship"])
        .current_dir(&origin)
        .output()
        .unwrap()
        .stdout
        .is_empty()
}

fn refusal(output: &std::process::Output) -> serde_json::Value {
    assert!(!output.status.success(), "delivery should be refused");
    let text = String::from_utf8_lossy(&output.stdout);
    let json: serde_json::Value = serde_json::from_str(&text).unwrap_or_else(|e| {
        panic!(
            "no JSON ({e}): {text} {}",
            String::from_utf8_lossy(&output.stderr)
        )
    });
    assert_eq!(json["code"], "deliver.contract_failed", "{json}");
    json
}

/// A stub binary labelled `label`: `greet` prints `hello`, and `farewell` prints `bye` when
/// `farewell` is true.
fn stub(label: &str, farewell: bool) -> String {
    let bye = if farewell {
        "farewell) echo bye;;"
    } else {
        "farewell) echo unsupported;;"
    };
    format!("# {label}\ncase \"$1\" in\n  greet) echo hello;;\n  {bye}\nesac\n")
}

/// Prepare the `released` and `candidate` binaries in `api` and the
/// documentation in `web`, all committed on the feature branch.
fn binaries(root: &Utf8Path, released_farewell: bool, candidate_farewell: bool) {
    commit_files(
        root,
        "api",
        "ship",
        &[
            ("bin/released", &stub("released", released_farewell)),
            ("bin/candidate", &stub("candidate", candidate_farewell)),
        ],
    );
    commit_files(
        root,
        "web",
        "ship",
        &[("docs/commands.txt", "greet|hello\nfarewell|bye\n")],
    );
}

fn binary_pilot(
    released_farewell: bool,
    candidate_farewell: bool,
) -> (camino::Utf8PathBuf, tempfile::TempDir) {
    let (guard, root) = hall_root();
    contract_hall(&root, BINARY_SCRIPT, "bin", "docs");
    binaries(&root, released_farewell, candidate_farewell);
    approve_plan(&root);
    (root, guard)
}

#[test]
fn pilot_binary_an_incompatible_candidate_refuses_delivery() {
    let (root, _guard) = binary_pilot(true, false);
    let (fp, preview) = fingerprint(&root);
    assert_eq!(
        preview["preview"]["contracts"][0]["id"], "pilot",
        "{preview}"
    );

    let json = refusal(&deliver(&root, &fp));

    assert_eq!(
        json["details"]["failed_roles"],
        serde_json::json!(["candidate"])
    );
    assert!(!origin_has_branch(&root, "api") && !origin_has_branch(&root, "web"));
}

#[test]
fn pilot_binary_a_publication_that_must_wait_names_the_released_role() {
    let (root, _guard) = binary_pilot(false, true);
    let (fp, _) = fingerprint(&root);

    let json = refusal(&deliver(&root, &fp));

    assert_eq!(
        json["details"]["failed_roles"],
        serde_json::json!(["released"])
    );
    assert!(!origin_has_branch(&root, "api") && !origin_has_branch(&root, "web"));
}

#[test]
fn pilot_binary_a_joint_success_delivers_with_evidence_for_both_roles() {
    let (root, _guard) = binary_pilot(true, true);
    let (fp, _) = fingerprint(&root);

    let output = deliver(&root, &fp);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let artifacts = json["contract_results"][0]["artifacts"]
        .as_array()
        .unwrap_or_else(|| panic!("{json}"));
    let roles: Vec<&str> = artifacts
        .iter()
        .map(|a| a["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["released", "candidate"], "{json}");
    assert!(
        artifacts
            .iter()
            .all(|a| a["passed"] == true && a["sha256"].as_str().unwrap().len() == 64)
    );
    assert!(origin_has_branch(&root, "api") && origin_has_branch(&root, "web"));
}

fn api_pilot() -> (camino::Utf8PathBuf, tempfile::TempDir) {
    let (guard, root) = hall_root();
    contract_hall(&root, API_SCRIPT, "api", "client");
    // The first slice is compatible: the client reads fields the API has.
    commit_files(&root, "api", "ship", &[("api/fields.txt", "id\nname\n")]);
    commit_files(&root, "web", "ship", &[("client/used.txt", "id\nname\n")]);
    (root, guard)
}

#[test]
fn pilot_api_a_change_that_breaks_the_client_is_refused() {
    let (root, _guard) = api_pilot();
    commit_files(&root, "api", "ship", &[("api/fields.txt", "id\n")]);
    approve_plan(&root);
    let (fp, _) = fingerprint(&root);

    let json = refusal(&deliver(&root, &fp));

    assert_eq!(json["details"]["contract"], "pilot");
    assert!(!origin_has_branch(&root, "api") && !origin_has_branch(&root, "web"));
}

#[test]
fn pilot_api_a_change_outside_the_contract_paths_triggers_nothing() {
    let (_guard, root) = hall_root();
    contract_hall(&root, API_SCRIPT, "api", "client");
    commit_slice(&root, "api", "ship", "CHANGELOG.md");
    commit_slice(&root, "web", "ship", "README.md");
    approve_plan(&root);

    let (fp, preview) = fingerprint(&root);
    assert!(
        preview["preview"]["contracts"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "nothing is triggered: {preview}"
    );
    let output = deliver(&root, &fp);

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(origin_has_branch(&root, "api") && origin_has_branch(&root, "web"));
}
