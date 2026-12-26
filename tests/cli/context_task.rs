//! Task context across features: snapshots that never mix, staleness a
//! reviewer sees, and the attempts `context bind` records.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::{Utf8Path, Utf8PathBuf};
use serde_json::Value;

use crate::common::{hall_root, ivar};

fn packet(include: &[&str]) -> String {
    let context: String = include
        .iter()
        .map(|id| format!("- include: {id} — needed for the task\n"))
        .collect();
    format!(
        "### Task 1: Thing\n**Files:**\n- Create: `src/new.rs`\n**Context:**\n- profile: none — no profile\n{context}- [ ] **Step 1: Write the failing test**\n"
    )
}

fn ivar_in(root: &Utf8Path, args: &[&str]) -> assert_cmd::Command {
    let mut command = ivar();
    command
        .current_dir(root)
        .env("HOME", root.parent().unwrap().join("home"))
        .env_remove("IVAR_SESSION_ID")
        .env_remove("IVAR_HALL_ROOT")
        .arg("--json")
        .args(args);
    command
}

fn json(root: &Utf8Path, args: &[&str], code: i32) -> Value {
    let assert = ivar_in(root, args).assert().code(code);
    serde_json::from_slice(&assert.get_output().stdout).expect("valid json")
}

fn write(path: &Utf8Path, text: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn hall_with_features(features: &[(&str, &[&str])]) -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    for (feature, include) in features {
        for args in [["feature", "create", feature], ["plan", "create", feature]] {
            ivar().current_dir(&root).args(args).assert().success();
        }
        write(
            &root.join(format!(".ivar/features/{feature}/tasks/01-thing.md")),
            &packet(include),
        );
    }
    write(&root.join("docs/memory/decision/alpha.md"), "# Alpha\n");
    write(&root.join("docs/memory/decision/beta.md"), "# Beta\n");
    (guard, root)
}

fn save(root: &Utf8Path, name: &str, include: &[&str]) {
    let mut args = vec!["context", "inspect", "--save", name];
    for id in include {
        args.extend(["--include", id]);
    }
    ivar_in(root, &args).assert().code(0);
}

fn check(root: &Utf8Path, task: &str) -> Value {
    json(root, &["context", "check", task], 0)
}

#[test]
fn the_same_task_name_in_two_features_keeps_separate_snapshots_and_staleness() {
    let (_guard, root) = hall_with_features(&[
        ("checkout", &["memory:decision/alpha"]),
        ("billing", &["memory:decision/beta"]),
    ]);
    save(&root, "agent:checkout/01-thing", &["memory:decision/alpha"]);
    save(&root, "agent:billing/01-thing", &["memory:decision/beta"]);

    // Both snapshots exist: neither overwrote the other.
    let diff = json(
        &root,
        &[
            "context",
            "diff",
            "agent:checkout/01-thing",
            "agent:billing/01-thing",
        ],
        0,
    );
    let ids = |side: &str| -> Vec<String> {
        diff[side]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_owned())
            .collect()
    };
    assert!(ids("removed").contains(&"memory:decision/alpha".to_owned()));
    assert!(ids("added").contains(&"memory:decision/beta".to_owned()));

    assert_eq!(check(&root, "checkout/01-thing")["context"], "fresh");
    assert_eq!(check(&root, "billing/01-thing")["context"], "fresh");

    // A source changed during one task marks only that task stale.
    write(
        &root.join("docs/memory/decision/alpha.md"),
        "# Alpha, edited\n",
    );
    let stale = check(&root, "checkout/01-thing");
    assert_eq!(stale["context"], "stale");
    assert_eq!(stale["stale"][0]["id"], "memory:decision/alpha");
    assert_eq!(stale["stale"][0]["why"], "changed");
    assert!(stale["required_action"].as_str().is_some());
    assert_eq!(check(&root, "billing/01-thing")["context"], "fresh");

    // A source that no longer resolves is stale too.
    std::fs::remove_file(root.join("docs/memory/decision/beta.md")).unwrap();
    let gone = check(&root, "billing/01-thing");
    assert_eq!(gone["context"], "stale");
    assert_eq!(gone["stale"][0]["why"], "removed");
}

#[test]
fn an_include_that_was_not_recorded_is_unknown_never_fresh() {
    let (_guard, root) = hall_with_features(&[(
        "checkout",
        &["memory:decision/alpha", "memory:decision/missing"],
    )]);
    let assert = ivar_in(
        &root,
        &[
            "context",
            "inspect",
            "--save",
            "agent:checkout/01-thing",
            "--include",
            "memory:decision/alpha",
            "--include",
            "memory:decision/missing",
        ],
    )
    .assert()
    .code(0);
    let out: Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    assert_eq!(out["warnings"][0]["code"], "context.include_unresolved");

    let report = check(&root, "checkout/01-thing");
    assert_eq!(report["context"], "unknown");
    assert_eq!(report["unknown"][0], "memory:decision/missing");

    // No snapshot at all is unknown as well.
    assert_eq!(check(&root, "checkout/02-other")["context"], "unknown");
}

#[test]
fn include_needs_save_and_a_task_name() {
    let (_guard, root) = hall_with_features(&[("checkout", &[])]);
    ivar_in(
        &root,
        &["context", "inspect", "--include", "memory:decision/alpha"],
    )
    .assert()
    .failure();
    ivar_in(
        &root,
        &[
            "context",
            "inspect",
            "--save",
            "plain",
            "--include",
            "memory:decision/alpha",
        ],
    )
    .assert()
    .code(2);
}

#[test]
fn bind_appends_attempts_per_task_and_the_first_is_not_a_retry() {
    let (_guard, root) = hall_with_features(&[("checkout", &[]), ("billing", &[])]);
    let first = json(
        &root,
        &["context", "bind", "checkout/01-thing", "agent-a"],
        0,
    );
    assert_eq!(
        (first["attempt"].as_u64(), first["retry"].as_bool()),
        (Some(1), Some(false))
    );
    let retry = json(
        &root,
        &["context", "bind", "checkout/01-thing", "agent-b"],
        0,
    );
    assert_eq!(
        (retry["attempt"].as_u64(), retry["retry"].as_bool()),
        (Some(2), Some(true))
    );
    // The same id again keeps its number, and another feature starts at 1.
    let again = json(
        &root,
        &["context", "bind", "checkout/01-thing", "agent-a"],
        0,
    );
    assert_eq!(again["attempt"], 1);
    let other = json(
        &root,
        &["context", "bind", "billing/01-thing", "agent-c"],
        0,
    );
    assert_eq!(other["attempt"], 1);

    // An agent runs one task: binding it to a second task is refused.
    ivar_in(&root, &["context", "bind", "billing/01-thing", "agent-a"])
        .assert()
        .code(2);

    for bad in [["01-thing", "agent-a"], ["checkout/01-thing", "bad id"]] {
        ivar_in(&root, &["context", "bind", bad[0], bad[1]])
            .assert()
            .code(2);
    }
}

#[test]
fn a_policy_change_after_dispatch_is_flagged_with_the_required_action() {
    let (_guard, root) = hall_with_features(&[("checkout", &[])]);
    let policy =
        |rule: &str| format!("<!-- ivar:policy:start -->\n{rule}\n<!-- ivar:policy:end -->\n");
    write(&root.join("HALL.md"), &policy("Never force-push."));
    save(&root, "agent:checkout/01-thing", &[]);
    assert_eq!(check(&root, "checkout/01-thing")["context"], "fresh");

    write(&root.join("HALL.md"), &policy("Never force-push or amend."));

    let report = check(&root, "checkout/01-thing");
    assert_eq!(report["context"], "stale");
    assert!(
        report["stale"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["class"] == "policy")
    );
    assert!(
        report["required_action"]
            .as_str()
            .unwrap()
            .contains("policy")
    );
}

#[test]
fn context_report_list_is_empty_in_a_new_hall_and_refuses_a_session_id() {
    let (_guard, root) = hall_with_features(&[]);

    let report = json(&root, &["context", "report", "--list"], 0);

    assert_eq!(report["list"]["sessions"], serde_json::json!([]));
    assert_eq!(report["list"]["total"]["requests"], 0);
    assert_eq!(report["list"]["total"]["cost_usd"], 0.0);
    ivar_in(&root, &["context", "report", "some-session", "--list"])
        .assert()
        .code(2);
}

#[test]
fn context_suggest_includes_a_skill_only_when_the_packet_names_it() {
    const ID: &str = "skill:.ivar/skills/ledger/SKILL.md";
    let (_guard, root) = hall_with_features(&[("checkout", &[])]);
    write(
        &root.join(".ivar/skills/ledger/SKILL.md"),
        &format!(
            "---\nname: ledger\ndescription: Keep a ledger\n---\n{}\n",
            "Record each transfer. ".repeat(200)
        ),
    );
    let task = root.join(".ivar/features/checkout/tasks/01-thing.md");
    let ledger = || {
        json(&root, &["context", "suggest", "checkout", "01-thing"], 0)["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == ID)
            .cloned()
            .unwrap()
    };

    let required = || {
        json(&root, &["context", "suggest", "checkout", "01-thing"], 0)["required_tokens"].clone()
    };

    let available = ledger();
    assert_eq!(available["status"], "available");
    assert!(available["bytes"].as_u64().unwrap() < 100, "{available}");
    let required_without = required();

    write(&task, &packet(&[ID]));
    let included = ledger();
    assert_eq!(included["status"], "included");
    assert!(included["bytes"].as_u64().unwrap() > 4000, "{included}");
    // A skill is never required, so including it leaves the required cost as it was.
    assert_eq!(required(), required_without);

    write(
        &task,
        &packet(&[]).replace(
            "- profile: none — no profile\n",
            &format!("- profile: none — no profile\n- exclude: {ID} — not needed\n"),
        ),
    );
    assert_eq!(ledger()["status"], "excluded");
}

#[test]
fn context_suggest_answers_for_what_hall_md_imports_by_the_line_that_imports_it() {
    let (_guard, root) = hall_with_features(&[("checkout", &[])]);
    let hall = "<!-- ivar:policy:start -->\n@rules/policy.md\n<!-- ivar:policy:end -->\n\
                @rules/deferred.md\n@rules/both.md\n";
    write(&root.join("HALL.md"), hall);
    write(&root.join("rules/policy.md"), "Policy file.\n@shared.md\n");
    write(&root.join("rules/shared.md"), "Reached from policy.\n");
    write(
        &root.join("rules/deferred.md"),
        "Deferred file.\n@deep.md\n",
    );
    write(&root.join("rules/deep.md"), "Deep.\n@../HALL.md\n");
    write(&root.join("rules/both.md"), "Both.\n@shared.md\n");
    let report = || json(&root, &["context", "suggest", "checkout", "01-thing"], 0);
    let find = |report: &Value, id: &str| {
        report["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("{id} in {report}"))
    };
    const POLICY: &str = "instruction:HALL.md@rules/policy.md";
    const SHARED: &str = "instruction:HALL.md@rules/policy.md@shared.md";
    const DEFERRED: &str = "instruction:HALL.md@rules/deferred.md";
    const DEEP: &str = "instruction:HALL.md@rules/deferred.md@deep.md";

    let before = report();
    for id in [POLICY, SHARED] {
        assert_eq!(find(&before, id)["required"], true, "{id}");
    }
    for id in [DEFERRED, DEEP] {
        assert_eq!(find(&before, id)["required"], false, "{id}");
        assert_eq!(find(&before, id)["status"], "included", "{id}");
    }

    // Defer the region below the policy block, which holds two `@` lines.
    let id = before["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["id"].as_str())
        .find(|id| id.starts_with("instruction:HALL.md#L"))
        .unwrap()
        .to_owned();
    let inspected = json(&root, &["context", "inspect", "--detail"], 0);
    let version = inspected["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id.as_str())
        .unwrap()["version"]
        .clone();
    let manifest_path = root.join("ivar.json");
    let mut manifest: Value =
        serde_json::from_str(&std::fs::read_to_string(&manifest_path).unwrap()).unwrap();
    manifest["context"] = serde_json::json!({ "profiles": { "lean": { "on_demand": [{
        "source": id, "version": version, "reason": "rarely needed",
        "decided_by": "dev", "decided_at": "2026-12-26",
    }] } } });
    write(&manifest_path, &manifest.to_string());
    write(
        &root.join(".ivar/features/checkout/tasks/01-thing.md"),
        &packet(&[]).replace("profile: none — no profile", "profile: lean — small task"),
    );

    let after = report();
    for id in [DEFERRED, DEEP] {
        assert_eq!(find(&after, id)["status"], "deferred", "{id}");
        assert_eq!(find(&after, id)["required"], false, "{id}");
    }
    assert_eq!(find(&after, SHARED)["required"], true);
    assert_eq!(after["required_tokens"], before["required_tokens"]);
}

#[path = "context_task_execute.rs"]
mod execute;

#[test]
fn task_memory_refs_without_index() {
    let (_guard, root) = hall_with_features(&[("checkout", &[])]);
    let db = root.join(".ivar/memory.db");
    if db.exists() {
        std::fs::remove_file(&db).unwrap();
    }
    write(
        &root.join(".ivar/features/checkout/tasks/01-thing.md"),
        "### Task 1: Thing\n**Memory refs:** `docs/memory/decision/beta.md`, `docs/memory/decision/beta.md`, `.ivar/memory-local/preference/secret.md`\n- `docs/memory/decision/alpha.md`\n- `docs/memory/decision/missing.md`\n```\n**Memory refs:** secret\n```\n",
    );
    let report = json(&root, &["context", "suggest", "checkout", "01-thing"], 0);
    let ids: Vec<_> = report["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["id"].as_str())
        .filter(|id| id.starts_with("memory:"))
        .collect();
    assert_eq!(ids, vec!["memory:decision/beta", "memory:decision/alpha"]);
    let output = report.to_string();
    assert!(output.contains("Memory reference 5 unavailable: invalid or inaccessible shared page"));
    assert!(!output.contains("secret"));
    assert!(!db.exists());
    let human = ivar()
        .current_dir(&root)
        .args(["context", "suggest", "checkout", "01-thing"])
        .assert()
        .success();
    let output = String::from_utf8_lossy(&human.get_output().stdout);
    assert!(output.contains("memory:decision/beta"));
    assert!(!output.contains("secret"));
}
