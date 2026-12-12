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
    let packet = VALID.replace("Create: `src/new.rs`", "Modify: `api:api/src/lib.rs`");
    let (_guard, root) = hall_with_packet(&packet);
    let manifest_path = root.join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["repos"] = serde_json::json!([
        {"name": "api", "url": "https://example.invalid/api.git", "default_branch": "main"}
    ]);
    std::fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::create_dir_all(root.join(".ivar/repos/api/main/src")).unwrap();
    std::fs::write(root.join(".ivar/repos/api/main/src/lib.rs"), "").unwrap();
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
    std::fs::write(
        root.join(".ivar/features/checkout/tasks/01-thing.md"),
        packet.replace("api:api/", "api/"),
    )
    .unwrap();
    assert_eq!(lint_json(&root, 0)["problems"], 0);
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

#[test]
fn suggestions_keep_ambiguous_required_rules_first_and_lint_their_ids() {
    let packet = VALID.replace(
        "- Create: `src/new.rs`",
        "- Create: `src/new.rs`\n- Create: `api:src/other.rs`",
    );
    let (_guard, root) = hall_with_packet(&packet);
    let manifest_path = root.join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["repos"] = serde_json::json!([
        {"name": "api", "url": "https://example.invalid/api.git", "default_branch": "main"},
        {"name": "web", "url": "https://example.invalid/web.git", "default_branch": "main"}
    ]);
    manifest["context"]["budget"] = serde_json::json!({"window_tokens": 1});
    std::fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    for repo in ["api", "web"] {
        let dir = root.join(format!(".ivar/repos/{repo}/main/src"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("AGENTS.md"), "Always run the tests.").unwrap();
    }
    std::fs::write(
        root.join("HALL.md"),
        "<!-- ivar:policy:start -->\nKeep records in plain text.\n<!-- ivar:policy:end -->\n",
    )
    .unwrap();
    let alias = root.join("AGENTS.md");
    if alias.symlink_metadata().is_ok() {
        std::fs::remove_file(&alias).unwrap();
    }
    std::fs::write(alias, "Use the hall's shared validation commands.").unwrap();
    seed_suggestion_sources(&root);
    let result = command_json(&root, &["context", "suggest", "checkout", "01-thing"], 0);
    let candidates = result["candidates"].as_array().unwrap();
    assert!(candidates[0]["id"].as_str().unwrap().starts_with("policy:"));
    let pos = |id: &str| candidates.iter().position(|item| item["id"] == id).unwrap();
    let api = pos("instruction:api/src/AGENTS.md");
    let web = pos("instruction:web/src/AGENTS.md");
    let hall_alias = pos("instruction:AGENTS.md");
    assert!(hall_alias > 0 && api > hall_alias && web > api);
    assert_eq!(candidates[api]["reasons"].as_array().unwrap().len(), 2);
    for item in &candidates[..=web] {
        assert_eq!(item["required"], true);
        assert!(item["tokens"]["max"].as_u64().unwrap() > 0);
    }
    assert_eq!(candidates[api]["status"], "ambiguous");
    assert!(result["required_excess_tokens"].as_u64().unwrap() > 0);

    let memory = pos("memory:decision/testing");
    let graph = pos("graph:api/src/helper.rs");
    assert!(memory > web && graph > memory);
    assert_eq!(candidates[graph]["status"], "included");
    assert_eq!(candidates[memory]["scopes"].as_array().unwrap().len(), 2);
    assert!(
        candidates[graph + 1..]
            .iter()
            .any(|item| item["id"].as_str().unwrap().starts_with("skill:"))
    );
    assert!(
        result["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|note| note["status"] == "unavailable")
    );

    let with_context = packet.replace(
        "**Readers:**",
        &format!(
            "**Context:**\n- include: {} — hall policy\n- include: {} — path rule\n- include: {} — prior decision\n- include: {} — related file\n**Readers:**",
            candidates[0]["id"].as_str().unwrap(),
            candidates[api]["id"].as_str().unwrap(),
            candidates[memory]["id"].as_str().unwrap(),
            candidates[graph]["id"].as_str().unwrap(),
        ),
    );
    std::fs::write(
        root.join(".ivar/features/checkout/tasks/01-thing.md"),
        with_context,
    )
    .unwrap();
    assert_eq!(lint_json(&root, 0)["problems"], 0);
    assert_unreadable_graph_neighbour(&root);
}

fn assert_unreadable_graph_neighbour(root: &Utf8Path) {
    let helper = root.join(".ivar/repos/api/main/src/helper.rs");
    std::fs::remove_file(&helper).unwrap();
    for oversized in [false, true] {
        if oversized {
            std::fs::File::create(&helper)
                .unwrap()
                .set_len(1024 * 1024 + 1)
                .unwrap();
        }
        let result = command_json(root, &["context", "suggest", "checkout", "01-thing"], 0);
        let item = result["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["id"] == "graph:api/src/helper.rs")
            .unwrap();
        assert_eq!(item["status"], "unavailable");
        assert!(item["tokens"].is_null());
        assert!(item["reasons"].to_string().contains("could not be read"));
    }
}

#[test]
fn suggestions_use_checkout_evidence_before_a_single_promotion() {
    use ivar::domain::{
        feature::Feature,
        name::{FeatureName, RepoName},
    };
    use ivar::store::layout::Layout;

    let (_guard, root) = hall_with_packet(&VALID.replace(
        "- Create: `src/new.rs`",
        "- Modify: `src/web.rs`\n- Create: `new/api.rs`",
    ));
    let manifest_path = root.join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["repos"] = serde_json::json!([
        {"name": "api", "url": "https://example.invalid/api.git", "default_branch": "main"},
        {"name": "web", "url": "https://example.invalid/web.git", "default_branch": "main"}
    ]);
    std::fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    let layout = Layout::at(root.clone());
    let name = FeatureName::new("checkout").unwrap();
    let api = RepoName::new("api").unwrap();
    let mut feature = Feature::read(&layout, &name).unwrap().unwrap();
    feature.promote(api.clone());
    feature.write(&layout).unwrap();
    let api_root = layout.repo_worktree(&api, &feature.branch);
    let web_root = root.join(".ivar/repos/web/main");
    for checkout in [&api_root, &web_root] {
        std::fs::create_dir_all(checkout.join("src")).unwrap();
        std::fs::write(checkout.join("src/AGENTS.md"), "Follow the local rules.").unwrap();
    }
    std::fs::write(api_root.join("AGENTS.md"), "Run API tests.").unwrap();
    std::fs::write(web_root.join("src/web.rs"), "fn web() {}").unwrap();
    std::fs::write(
        layout.plan_dir(&name).join("plan.md"),
        "---\nrepos: [web]\n---\n# Plan\n",
    )
    .unwrap();

    let result = command_json(&root, &["context", "suggest", "checkout", "01-thing"], 0);
    let candidates = result["candidates"].as_array().unwrap();
    assert!(
        candidates
            .iter()
            .any(|item| item["id"] == "instruction:web/src/AGENTS.md")
    );
    assert!(
        candidates
            .iter()
            .any(|item| item["id"] == "instruction:api/AGENTS.md")
    );
    assert!(
        candidates
            .iter()
            .all(|item| item["id"] != "instruction:api/src/AGENTS.md")
    );
}

fn seed_suggestion_sources(root: &Utf8Path) {
    use ivar::store::{graph::db::GraphDb, layout::Layout, memory::db::MemoryDb};

    let layout = Layout::at(root.to_owned());
    let page = root.join("docs/memory/decision/testing.md");
    std::fs::create_dir_all(page.parent().unwrap()).unwrap();
    std::fs::write(&page, "# Testing decision").unwrap();
    let memory = MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    memory.conn().execute_batch(
        "INSERT INTO pages (path, kind, tier, title, size, mtime_ns, content_hash, indexed_at)
         VALUES ('docs/memory/decision/testing.md', 'decision', 'semantic', 'Testing', 17, 1, 'h', 't');
         INSERT INTO page_anchors (page_path, repo, path)
         VALUES ('docs/memory/decision/testing.md', 'api', 'src/new.rs'),
                ('docs/memory/decision/testing.md', 'web', 'src/new.rs');",
    ).unwrap();

    let checkout = root.join(".ivar/repos/api/main");
    let skill = checkout.join(".agents/skills/testing");
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        "---\nname: testing\ndescription: Run tests\n---\nTest the change.",
    )
    .unwrap();
    std::fs::write(checkout.join("src/helper.rs"), "fn helper() {}").unwrap();
    let graph = GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    graph
        .insert_repo("api", checkout.as_str(), "main", None)
        .unwrap();
    graph
        .upsert_file("api", "src/new.rs", "task", 0, 1)
        .unwrap();
    graph
        .upsert_file("api", "src/helper.rs", "helper", 0, 14)
        .unwrap();
    graph.conn().execute_batch(
        "INSERT INTO symbols (file_id, repo, name, kind, start_line, start_col, end_line, end_col)
         SELECT id, repo, 'helper', 'function', 1, 1, 1, 1 FROM files WHERE path = 'src/helper.rs';
         INSERT INTO edges (repo, file_id, to_symbol_id, kind, line, col)
         SELECT repo, id, (SELECT id FROM symbols WHERE name = 'helper'), 'call', 1, 1
         FROM files WHERE path = 'src/new.rs';",
    ).unwrap();
}
