//! Contract of `ivar plan lint`: exit `0` on a clean packet, exit `1` on a
//! packet with problems, and one warning with its own code per problem.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use crate::common::{hall_root, ivar};
use camino::Utf8Path;

const VALID: &str = "### Task 1: Thing\n\
**Files:**\n\
- Create: `src/new.rs`\n\
**Readers:**\n\
- `git grep -n thing`\n\
\x20 ```\n\
\x20 no readers outside the declared files\n\
\x20 ```\n\
**Interfaces:**\n\
- Consumes: none\n\
- Produces: none\n\
- [ ] **Step 1: Write the failing test**\n";

fn hall_with_packet(packet: &str) -> (tempfile::TempDir, camino::Utf8PathBuf) {
    let (guard, root) = hall_root();
    ivar().current_dir(&root).arg("init").assert().success();
    ivar()
        .current_dir(&root)
        .args(["feature", "create", "checkout"])
        .assert()
        .success();
    ivar()
        .current_dir(&root)
        .args(["plan", "create", "checkout"])
        .assert()
        .success();
    let tasks = root.join(".ivar/features/checkout/tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    std::fs::write(tasks.join("01-thing.md"), packet).unwrap();
    (guard, root)
}

fn lint_json(root: &Utf8Path, expected_exit: i32) -> serde_json::Value {
    command_json(root, &["plan", "lint", "checkout"], expected_exit)
}

#[test]
fn a_valid_packet_exits_zero() {
    let (_guard, root) = hall_with_packet(VALID);

    let value = lint_json(&root, 0);

    assert_eq!(value["ok"], true);
    assert_eq!(value["problems"], 0);
    assert_eq!(value["packets"][0], "01-thing.md");
    assert!(value.get("warnings").is_none());
}

#[test]
fn an_invalid_packet_exits_one_with_a_code_per_problem() {
    let packet = VALID.replace(
        "  ```\n  no readers outside the declared files\n  ```\n",
        "",
    ) + "- [ ] **Step 3: Implement** TODO\n";
    let (_guard, root) = hall_with_packet(&packet);

    let value = lint_json(&root, 1);

    assert_eq!(value["problems"], 2);
    let codes: Vec<&str> = value["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|warning| warning["code"].as_str().unwrap())
        .collect();
    assert_eq!(
        codes,
        ["plan.lint.readers_without_output", "plan.lint.placeholder"]
    );
}

#[test]
fn the_human_surface_names_each_problem_on_stderr() {
    let (_guard, root) = hall_with_packet(&(VALID.to_owned() + "- [ ] **Step 2: Run** <NNN>\n"));

    let assert = ivar()
        .current_dir(&root)
        .args(["plan", "lint", "checkout"])
        .assert()
        .code(1);
    let stderr = String::from_utf8(assert.get_output().stderr.clone()).unwrap();

    assert!(
        stderr.contains("01-thing.md:13") && stderr.contains("plan.lint.number_placeholder"),
        "{stderr}"
    );
}

#[test]
fn a_feature_with_no_packets_is_refused() {
    let (_guard, root) = hall_with_packet(VALID);
    std::fs::remove_file(root.join(".ivar/features/checkout/tasks/01-thing.md")).unwrap();

    let value: serde_json::Value = serde_json::from_slice(
        &ivar()
            .current_dir(&root)
            .args(["--json", "plan", "lint", "checkout"])
            .assert()
            .code(2)
            .get_output()
            .stdout
            .clone(),
    )
    .unwrap();

    assert_eq!(value["code"], "plan.no_packets");
}

#[test]
fn approval_rejects_packets_without_readers_and_leaves_the_plan_pending() {
    let (_guard, root) = hall_with_packet(&VALID.replace("**Readers:**", "**References:**"));
    approve_upstream(&root);

    let failure = approve_plan_json(&root, 2);

    assert_eq!(failure["code"], "plan.invalid_packets");
    let diagnostics = failure["actual"].as_str().unwrap();
    assert!(diagnostics.contains("01-thing.md"));
    assert!(diagnostics.contains("plan.lint.readers_missing"));

    let status = command_json(&root, &["plan", "status", "checkout"], 0);
    let plan = status["gates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|gate| gate["gate"] == "plan")
        .unwrap();
    assert_eq!(plan["state"], "pending");
}

#[test]
fn approval_rejects_a_packet_that_does_not_wait_for_its_interface_producer() {
    let (_guard, root) = hall_with_packet(VALID);
    let dir = root.join(".ivar/features/checkout");
    std::fs::write(
        dir.join("plan.md"),
        "\
# Plan

## Interfaces

| Signature | Produced by | Consumed by |
| --- | --- | --- |
| `fn thing() -> u32` | 1 | 2 |

| Task | Points | Blocked by | Outcome |
| --- | ---: | --- | --- |
| `tasks/01-thing.md` | 1 | — | thing |
| `tasks/02-user.md` | 1 | — | uses it |
",
    )
    .unwrap();
    std::fs::write(
        dir.join("tasks/02-user.md"),
        VALID.replace("Task 1: Thing", "Task 2: User"),
    )
    .unwrap();
    approve_upstream(&root);

    let failure = approve_plan_json(&root, 2);

    assert_eq!(failure["code"], "plan.invalid_packets");
    let diagnostics = failure["actual"].as_str().unwrap();
    assert!(diagnostics.contains("02-user.md"));
    assert!(diagnostics.contains("plan.lint.missing_dependency"));
}

#[test]
fn approval_accepts_valid_packets_and_plans_without_packets() {
    let (_guard, root) = hall_with_packet(VALID);
    approve_upstream(&root);

    assert_eq!(approve_plan_json(&root, 0)["gate"], "plan");

    std::fs::remove_file(root.join(".ivar/features/checkout/tasks/01-thing.md")).unwrap();

    assert_eq!(approve_plan_json(&root, 0)["gate"], "plan");
}

#[test]
fn only_explicit_lint_reports_missing_files_in_a_repo() {
    let packet = VALID.replace("Create: `src/new.rs`", "Modify: `src/missing.rs`");
    let (_guard, root) = hall_with_packet(&packet);
    let manifest_path = root.join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["repos"] = serde_json::json!([
        {"name": "api", "url": "https://example.invalid/api.git", "default_branch": "main"}
    ]);
    std::fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::create_dir_all(root.join(".ivar/repos/api/main/src")).unwrap();
    std::fs::write(
        root.join(".ivar/features/checkout/plan.md"),
        "---\nrepos: [api]\n---\n# Plan\n",
    )
    .unwrap();
    approve_upstream(&root);

    assert_eq!(approve_plan_json(&root, 0)["gate"], "plan");
    assert_eq!(
        lint_json(&root, 1)["warnings"][0]["code"],
        "plan.lint.modify_missing"
    );
}

fn approve_upstream(root: &Utf8Path) {
    for gate in ["requirements", "analysis"] {
        ivar()
            .current_dir(root)
            .args(["plan", "approve", "checkout", gate])
            .assert()
            .code(0);
    }
}

fn approve_plan_json(root: &Utf8Path, expected_exit: i32) -> serde_json::Value {
    command_json(
        root,
        &["plan", "approve", "checkout", "plan"],
        expected_exit,
    )
}

fn command_json(root: &Utf8Path, args: &[&str], expected_exit: i32) -> serde_json::Value {
    let assert = ivar()
        .current_dir(root)
        .arg("--json")
        .args(args)
        .assert()
        .code(expected_exit);
    serde_json::from_slice(&assert.get_output().stdout).expect("valid json")
}
