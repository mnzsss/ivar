//! `ivar context optimize`: proposals from findings, a dry run that changes
//! nothing, and an apply that is guarded, backed up and validated. No network.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::collections::BTreeMap;
use std::process::Output;

use camino::{Utf8Path, Utf8PathBuf};
use ivar::domain::context::content_hash;
use ivar::domain::context::proposal::{
    Destination, Layer, Origin, Proposal, SCHEMA_VERSION, SourceHash, proposal_id, unified_diff,
};
use serde_json::{Value, json};

use crate::common::{hall_root, ivar};

struct Fixture {
    _guard: tempfile::TempDir,
    root: Utf8PathBuf,
    home: Utf8PathBuf,
}

const REPO_AGENTS: &str = ".ivar/repos/repo-a/main/AGENTS.md";

impl Fixture {
    fn new() -> Self {
        let (guard, root) = hall_root();
        let home = root.parent().unwrap().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let fixture = Self {
            _guard: guard,
            root,
            home,
        };
        fixture.run(&["init", "--provider", "claude-code"]);
        fixture.run(&["sync"]);
        fixture
    }

    /// A hall with one repo whose `AGENTS.md` imports a file that is gone.
    fn with_broken_import() -> Self {
        let fixture = Self::new();
        let path = fixture.root.join("ivar.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        manifest["repos"] = json!([
            {"name": "repo-a", "url": "https://example.invalid/a.git", "default_branch": "main"}
        ]);
        fixture.write(path.as_str(), &manifest.to_string());
        fixture.write(
            REPO_AGENTS,
            "# Rules\nRun the tests.\n@missing.md\nKeep it short.\n",
        );
        fixture
    }

    fn command(&self, args: &[&str]) -> assert_cmd::Command {
        let mut command = ivar();
        command
            .current_dir(&self.root)
            .env("HOME", &self.home)
            .args(args);
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn json(&self, args: &[&str]) -> (i32, Value) {
        let mut all = vec!["--json"];
        all.extend(args);
        let output = self.run(&all);
        let value = serde_json::from_slice(&output.stdout).unwrap_or_else(|e| {
            panic!(
                "not json ({e}): {}",
                String::from_utf8_lossy(&output.stdout)
            )
        });
        (output.status.code().unwrap(), value)
    }

    fn write(&self, relative: &str, text: &str) {
        let path = self.root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, relative: &str) -> String {
        std::fs::read_to_string(self.root.join(relative)).unwrap()
    }

    /// Every file of the hall outside the proposals directory, by content.
    fn snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        fn walk(dir: &Utf8Path, root: &Utf8Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = Utf8PathBuf::from_path_buf(entry.unwrap().path()).unwrap();
                let relative = path.strip_prefix(root).unwrap().to_string();
                // SQLite creates empty WAL sidecars when a database is opened to
                // read; the database file itself is compared.
                let sidecar = relative.ends_with(".db-shm") || relative.ends_with(".db-wal");
                if relative == ".ivar/context" || relative == ".git" || sidecar {
                    continue;
                }
                if path.is_dir() {
                    walk(&path, root, out);
                } else if let Ok(bytes) = std::fs::read(&path) {
                    out.insert(relative, bytes);
                }
            }
        }
        let mut out = BTreeMap::new();
        walk(&self.root, &self.root, &mut out);
        out
    }

    /// Store a proposal that edits `path` from its current text to `new`.
    fn store_edit(&self, path: &str, new: &str, kind: &str) -> Proposal {
        let old = self.read(path);
        let origin = Origin {
            path: path.to_owned(),
            source: None,
        };
        let destination = Destination {
            path: path.to_owned(),
            source: None,
            kind: kind.to_owned(),
            exists: true,
        };
        let edit = unified_diff(path, Some(&old), new);
        let proposal = Proposal {
            schema_version: SCHEMA_VERSION,
            id: proposal_id(&origin, &destination, Some(&edit)),
            layer: Layer::Semantic,
            origin,
            destination,
            reason: "test".to_owned(),
            evidence: vec!["context.size".to_owned()],
            edit: Some(edit),
            sources: vec![SourceHash {
                path: path.to_owned(),
                sha256: content_hash(old.as_bytes()),
            }],
            applicable: true,
            created_at: "2026-01-01T00:00:00Z".to_owned(),
        };
        let dir = self.root.join(".ivar/context/proposals");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("{}.json", proposal.id)),
            serde_json::to_vec_pretty(&proposal).unwrap(),
        )
        .unwrap();
        proposal
    }
}

fn applicable(report: &Value) -> Value {
    report["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["applicable"] == true)
        .unwrap_or_else(|| panic!("no applicable proposal: {report}"))
        .clone()
}

#[test]
fn each_proposal_names_its_origin_destination_and_reason() {
    let fixture = Fixture::with_broken_import();

    let (code, report) = fixture.json(&["context", "optimize"]);

    assert_eq!(code, 0, "{report}");
    assert_eq!(report["schema"], "ivar.context.optimize/1");
    let proposal = applicable(&report);
    assert_eq!(proposal["origin"]["path"], REPO_AGENTS);
    assert_eq!(proposal["destination"]["path"], REPO_AGENTS);
    assert_eq!(proposal["destination"]["exists"], true);
    assert_eq!(proposal["layer"], "deterministic");
    assert!(
        proposal["reason"]
            .as_str()
            .unwrap()
            .contains("usage: unknown"),
        "{proposal}"
    );
    assert!(
        proposal["edit"].as_str().unwrap().contains("-@missing.md"),
        "{proposal}"
    );
    assert_eq!(proposal["sources"][0]["path"], REPO_AGENTS);
    assert_eq!(proposal["id"].as_str().unwrap().len(), 12);
    let stored = fixture.root.join(format!(
        ".ivar/context/proposals/{}.json",
        proposal["id"].as_str().unwrap()
    ));
    assert!(stored.exists());
    let human = fixture.run(&["context", "optimize"]);
    let text = String::from_utf8_lossy(&human.stdout);
    assert!(text.contains("origin:") && text.contains("destination:") && text.contains("reason:"));
}

#[test]
fn a_dry_run_changes_no_workspace_memory_or_config_file() {
    let fixture = Fixture::with_broken_import();
    fixture.run(&["doctor"]);
    let before = fixture.snapshot();

    let dry = fixture.run(&["context", "optimize", "--dry-run"]);
    let plain = fixture.run(&["context", "optimize"]);

    assert_eq!(dry.status.code(), Some(0));
    assert_eq!(plain.status.code(), Some(0));
    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn a_repo_file_is_never_written_and_becomes_a_plan_draft() {
    let fixture = Fixture::with_broken_import();
    let (_, report) = fixture.json(&["context", "optimize"]);
    let id = applicable(&report)["id"].as_str().unwrap().to_owned();
    let before = fixture.read(REPO_AGENTS);

    let without = fixture.run(&["context", "optimize", "--apply", &id, "--yes"]);
    assert_eq!(without.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&without.stdout).contains("optimize.feature_required"));
    let unknown = fixture.run(&[
        "context",
        "optimize",
        "--apply",
        &id,
        "--yes",
        "--feature",
        "nope",
    ]);
    assert_eq!(unknown.status.code(), Some(1));

    std::fs::create_dir_all(fixture.root.join(".ivar/features/f1")).unwrap();
    let (code, applied) = fixture.json(&[
        "context",
        "optimize",
        "--apply",
        &id,
        "--yes",
        "--feature",
        "f1",
    ]);
    assert_eq!(code, 0, "{applied}");
    assert_eq!(applied["apply"]["applied"][0]["kind"], "plan_draft");
    let draft = fixture.read(&format!(".ivar/features/f1/context-proposal-{id}.md"));
    assert!(draft.contains("-@missing.md") && draft.contains(&id));
    assert_eq!(fixture.read(REPO_AGENTS), before);

    let again = fixture.run(&[
        "context",
        "optimize",
        "--apply",
        &id,
        "--yes",
        "--feature",
        "f1",
    ]);
    assert_eq!(again.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&again.stdout).contains("optimize.draft_exists"));
    assert_eq!(fixture.read(REPO_AGENTS), before);
}

#[test]
fn only_approved_changes_apply_and_without_a_terminal_yes_is_required() {
    let fixture = Fixture::new();
    fixture.write("notes/a.md", "keep\nremove me\nkeep too\n");
    fixture.write("notes/b.md", "one\ntwo\n");
    let a = fixture.store_edit("notes/a.md", "keep\nkeep too\n", "instruction");
    let b = fixture.store_edit("notes/b.md", "one\n", "instruction");

    let refused = fixture.run(&["context", "optimize", "--apply", &a.id, &b.id]);
    assert_eq!(refused.status.code(), Some(1));
    assert_eq!(fixture.read("notes/a.md"), "keep\nremove me\nkeep too\n");
    assert!(String::from_utf8_lossy(&refused.stdout).contains("optimize.confirmation_required"));

    let (code, applied) = fixture.json(&["context", "optimize", "--apply", &a.id, "--yes"]);
    assert_eq!(code, 0, "{applied}");
    assert_eq!(fixture.read("notes/a.md"), "keep\nkeep too\n");
    assert_eq!(
        fixture.read("notes/b.md"),
        "one\ntwo\n",
        "b was not approved"
    );
    assert_eq!(
        applied["apply"]["validation"]["status"], "passed",
        "{applied}"
    );
    let backup = applied["apply"]["recovery"][0]["backup"].as_str().unwrap();
    assert_eq!(fixture.read(backup), "keep\nremove me\nkeep too\n");
    let restore = applied["apply"]["recovery"][0]["command"].as_str().unwrap();
    assert!(restore.starts_with("cp -p -- "), "{restore}");
    let status = std::process::Command::new("sh")
        .args(["-c", restore])
        .current_dir(&fixture.root)
        .status()
        .unwrap();
    assert!(status.success());
    assert_eq!(fixture.read("notes/a.md"), "keep\nremove me\nkeep too\n");
}

#[test]
fn a_changed_source_hash_blocks_the_apply() {
    let fixture = Fixture::new();
    fixture.write("notes/a.md", "keep\nremove me\n");
    let proposal = fixture.store_edit("notes/a.md", "keep\n", "instruction");
    fixture.write("notes/a.md", "keep\nremove me\nsomeone added this\n");

    let output = fixture.run(&["context", "optimize", "--apply", &proposal.id, "--yes"]);

    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stdout).contains("optimize.source_changed"));
    assert_eq!(
        fixture.read("notes/a.md"),
        "keep\nremove me\nsomeone added this\n"
    );
}

#[test]
fn a_destination_that_appeared_blocks_the_apply() {
    let fixture = Fixture::new();
    fixture.write("notes/a.md", "x\n");
    let mut proposal = fixture.store_edit("notes/a.md", "y\n", "instruction");
    std::fs::remove_file(
        fixture
            .root
            .join(format!(".ivar/context/proposals/{}.json", proposal.id)),
    )
    .unwrap();
    proposal.destination.path = "notes/new.md".to_owned();
    proposal.destination.exists = false;
    proposal.id = proposal_id(
        &proposal.origin,
        &proposal.destination,
        proposal.edit.as_deref(),
    );
    fixture.write(
        &format!(".ivar/context/proposals/{}.json", proposal.id),
        &serde_json::to_string(&proposal).unwrap(),
    );
    fixture.write("notes/new.md", "someone made it\n");

    let output = fixture.run(&["context", "optimize", "--apply", &proposal.id, "--yes"]);

    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stdout).contains("optimize.source_changed"));
}

#[test]
fn no_policy_region_is_touched() {
    let fixture = Fixture::new();
    let hall = fixture.read("HALL.md");
    assert!(hall.contains("<!-- ivar:policy:start -->"));
    let rewrites_policy = hall.replace(
        "<!-- ivar:policy:start -->\n<!-- ivar:policy:end -->",
        "<!-- ivar:policy:start -->\nsneaky\n<!-- ivar:policy:end -->",
    );
    assert_ne!(rewrites_policy, hall);
    let policy_edit = fixture.store_edit("HALL.md", &rewrites_policy, "instruction");
    let dropped = hall.replace("<!-- ivar:policy:start -->\n<!-- ivar:policy:end -->\n", "");
    let drop_edit = fixture.store_edit("HALL.md", &dropped, "instruction");
    let into_policy = fixture.store_edit("HALL.md", &format!("{hall}more\n"), "policy");
    let before = fixture.snapshot();

    for id in [&policy_edit.id, &drop_edit.id, &into_policy.id] {
        let output = fixture.run(&["context", "optimize", "--apply", id, "--yes"]);
        assert_eq!(output.status.code(), Some(1), "{id}");
    }

    assert_eq!(fixture.snapshot(), before);

    // An edit that leaves every policy byte alone is fine.
    let outside = fixture.store_edit("HALL.md", &format!("{hall}\nA note.\n"), "instruction");
    let (code, applied) = fixture.json(&["context", "optimize", "--apply", &outside.id, "--yes"]);
    assert_eq!(code, 0, "{applied}");
    assert!(fixture.read("HALL.md").ends_with("A note.\n"));
    assert!(fixture.read("HALL.md").starts_with(&hall));
}

#[test]
fn generated_and_owned_files_are_never_written() {
    let fixture = Fixture::new();
    fixture.write("AGENTS.md", "generated\n");
    let generated = fixture.store_edit("AGENTS.md", "edited\n", "instruction");
    let manifest = fixture.store_edit("ivar.json", "{}\n", "instruction");
    let before = fixture.snapshot();

    for id in [&generated.id, &manifest.id] {
        let output = fixture.run(&["context", "optimize", "--apply", id, "--yes"]);
        assert_eq!(output.status.code(), Some(1), "{id}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("optimize.not_writable"));
    }

    assert_eq!(fixture.snapshot(), before);
}

#[test]
fn a_tampered_or_unknown_proposal_is_refused() {
    let fixture = Fixture::new();
    fixture.write("notes/a.md", "a\nb\n");
    let proposal = fixture.store_edit("notes/a.md", "a\n", "instruction");
    let path = format!(".ivar/context/proposals/{}.json", proposal.id);
    let mut value: Value = serde_json::from_str(&fixture.read(&path)).unwrap();
    value["destination"]["path"] = json!("notes/other.md");
    fixture.write(&path, &value.to_string());

    for id in [proposal.id.as_str(), "ffffffffffff", "../../etc/x"] {
        let output = fixture.run(&["context", "optimize", "--apply", id, "--yes"]);
        assert_eq!(output.status.code(), Some(1), "{id}");
    }
    assert_eq!(fixture.read("notes/a.md"), "a\nb\n");
}

#[test]
fn a_failed_validation_reports_and_offers_recovery() {
    let fixture = Fixture::new();
    fixture.write("docs/memory/decision/a.md", "# A\nfine\n");
    let proposal = fixture.store_edit(
        "docs/memory/decision/a.md",
        "# A\n[gone](../gotcha/gone.md)\n",
        "memory",
    );

    let (code, report) = fixture.json(&["context", "optimize", "--apply", &proposal.id, "--yes"]);

    assert_eq!(code, 1, "{report}");
    assert_eq!(
        report["apply"]["validation"]["status"], "failed",
        "{report}"
    );
    assert!(
        report["apply"]["validation"]["new_findings"][0]
            .as_str()
            .unwrap()
            .starts_with("context.reference_broken"),
        "{report}"
    );
    assert_eq!(report["apply"]["applied"][0]["id"], proposal.id);
    let restore = report["apply"]["recovery"][0]["command"].as_str().unwrap();
    let human = fixture.run(&["context", "optimize", "--apply", "ffffffffffff", "--yes"]);
    assert!(String::from_utf8_lossy(&human.stdout).contains("not everything was applied cleanly"));
    std::process::Command::new("sh")
        .args(["-c", restore])
        .current_dir(&fixture.root)
        .status()
        .unwrap();
    assert_eq!(fixture.read("docs/memory/decision/a.md"), "# A\nfine\n");
}

#[test]
fn a_dry_run_replaces_deterministic_proposals_and_keeps_semantic_ones() {
    let fixture = Fixture::with_broken_import();
    fixture.write("notes/a.md", "a\nb\n");
    let semantic = fixture.store_edit("notes/a.md", "a\n", "instruction");
    let (_, first) = fixture.json(&["context", "optimize"]);
    let id = applicable(&first)["id"].as_str().unwrap().to_owned();
    fixture.write(REPO_AGENTS, "# Rules\n");

    let (_, second) = fixture.json(&["context", "optimize"]);

    let dir = fixture.root.join(".ivar/context/proposals");
    assert!(!dir.join(format!("{id}.json")).exists(), "{second}");
    assert!(dir.join(format!("{}.json", semantic.id)).exists());
}

#[test]
fn forget_with_no_flag_deletes_the_proposals() {
    let fixture = Fixture::with_broken_import();
    fixture.run(&["context", "optimize"]);
    assert!(fixture.root.join(".ivar/context/proposals").exists());

    let (code, report) = fixture.json(&["context", "forget"]);

    assert_eq!(code, 0, "{report}");
    assert!(report["proposals"].as_u64().unwrap() >= 1);
    assert!(!fixture.root.join(".ivar/context/proposals").exists());
}

#[test]
fn apply_flags_need_apply() {
    let fixture = Fixture::new();
    for args in [
        ["context", "optimize", "--yes"],
        ["context", "optimize", "--feature=f"],
    ] {
        assert_eq!(fixture.run(&args).status.code(), Some(2));
    }
}

#[test]
fn a_duplicate_in_the_home_is_proposed_and_a_finding_without_one_is_listed() {
    let fixture = Fixture::new();
    let mut manifest: Value = serde_json::from_str(&fixture.read("ivar.json")).unwrap();
    for dir in [".claude/skills", ".agents/skills"] {
        let path = fixture.home.join(dir).join("x/SKILL.md");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, "---\nname: x\n---\nBody\n").unwrap();
    }

    manifest["providers"]["available"] = json!(["claude-code", "codex"]);
    fixture.write("ivar.json", &manifest.to_string());
    let (code, report) = fixture.json(&["context", "optimize"]);
    assert_eq!(code, 0, "{report}");
    assert!(
        !report.to_string().contains("context.duplicate"),
        "{report}"
    );

    manifest["providers"]["available"] = json!(["claude-code", "codex", "opencode"]);
    fixture.write("ivar.json", &manifest.to_string());
    let (code, report) = fixture.json(&["context", "optimize"]);

    assert_eq!(code, 0, "{report}");
    let proposal = report["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["evidence"][0] == "context.duplicate")
        .unwrap_or_else(|| panic!("no duplicate proposal: {report}"));
    assert_eq!(proposal["origin"]["path"], "~/.agents/skills/x/SKILL.md");
    assert_eq!(
        proposal["destination"]["path"],
        "~/.claude/skills/x/SKILL.md"
    );
    assert_eq!(proposal["destination"]["exists"], true);
    assert!(
        report["missing_evidence"]
            .to_string()
            .contains("no proposal for context.measurement_gap on provider:claude-code"),
        "{report}"
    );
}

/// One `session.tool` observation in each of `count` sessions.
fn observe_sessions(fixture: &Fixture, count: usize, body: &str) {
    let db =
        ivar::store::memory::db::MemoryDb::open(fixture.root.join(".ivar/memory.db").as_std_path())
            .unwrap();
    let now = ivar::domain::session::rfc3339_now();
    for n in 0..count {
        db.conn()
            .execute(
                "INSERT INTO observations
                   (event_id, source_event, occurred_at, session_id, native_session_id, provider,
                    ivar_version, feature, parent_feature, repo, origin, importance, attempt_id, body)
                 VALUES (?1, 'session.tool', ?2, '', ?3, 'claude-code', '', '', '', '', 'harness', 1, '', ?4)",
                rusqlite::params![format!("opt-{n}"), now, format!("native-{n}"), body],
            )
            .unwrap();
    }
}

#[test]
fn an_unused_server_gets_a_config_recommendation_and_never_an_edit() {
    let fixture = Fixture::new();
    let added = fixture.run(&["mcp", "add", "idle", "--command", "npx"]);
    assert!(added.status.success(), "{added:?}");
    fixture.run(&["sync"]);
    observe_sessions(&fixture, 10, r#"{"input":{},"tool":"Read"}"#);

    let (code, report) = fixture.json(&["context", "optimize"]);

    assert_eq!(code, 0, "{report}");
    let proposal = report["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["destination"]["source"] == "tool_schema:idle")
        .unwrap_or_else(|| panic!("no proposal for the idle server: {report}"));
    assert_eq!(proposal["origin"]["path"], "ivar.json");
    assert_eq!(proposal["destination"]["path"], "ivar.json");
    assert_eq!(proposal["destination"]["kind"], "config");
    assert_eq!(proposal["applicable"], false);
    assert!(
        proposal.get("edit").is_none_or(Value::is_null),
        "{proposal}"
    );
    assert!(
        proposal["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e == "context.unused"),
        "{proposal}"
    );
    assert!(
        !report
            .to_string()
            .contains("no proposal for context.unused"),
        "{report}"
    );
}

#[test]
fn each_unused_home_skill_copy_gets_a_skill_recommendation() {
    let fixture = Fixture::new();
    let paths = [
        ".claude/skills/shared/SKILL.md",
        ".codex/skills/shared/SKILL.md",
    ];
    for path in paths {
        fixture.write(
            fixture.home.join(path).as_str(),
            "---\nname: shared\ndescription: a personal skill\n---\nDo the thing.\n",
        );
    }
    observe_sessions(&fixture, 10, r#"{"input":{},"tool":"Read"}"#);

    let (code, report) = fixture.json(&["context", "optimize"]);

    assert_eq!(code, 0, "{report}");
    let proposals: Vec<_> = report["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| {
            p["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e == "context.unused")
        })
        .collect();
    for path in paths {
        let proposal = proposals
            .iter()
            .find(|p| p["destination"]["path"] == format!("~/{path}"))
            .unwrap_or_else(|| panic!("no unused skill proposal for {path}: {report}"));
        assert_eq!(proposal["destination"]["kind"], "skill");
        assert_eq!(proposal["applicable"], false);
        for copy in paths {
            assert!(
                proposal["evidence"]
                    .as_array()
                    .unwrap()
                    .contains(&json!(format!("external:{copy}"))),
                "{proposal}"
            );
        }
    }
}
