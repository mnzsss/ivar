//! `ivar context usage`: per-skill, per-tool and per-server use read from the
//! `session.tool` observations a fixture `memory.db` holds. No network.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use std::process::Output;

use camino::Utf8PathBuf;
use serde_json::{Value, json};

use crate::common::{hall_root, ivar};

struct Fixture {
    _guard: tempfile::TempDir,
    root: Utf8PathBuf,
    home: Utf8PathBuf,
}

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
        fixture
    }

    fn run(&self, args: &[&str]) -> Output {
        ivar()
            .current_dir(&self.root)
            .env("HOME", &self.home)
            .args(args)
            .output()
            .unwrap()
    }

    fn skill(&self, name: &str) {
        let path = self.root.join(format!(".ivar/skills/{name}/SKILL.md"));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(
            path,
            format!("---\nname: {name}\ndescription: hall skill\n---\nbody\n"),
        )
        .unwrap();
    }

    fn observe(&self, session: &str, at: &str, importance: u8, body: &Value) {
        let db = ivar::store::memory::db::MemoryDb::open(
            self.root.join(".ivar/memory.db").as_std_path(),
        )
        .unwrap();
        db.conn()
            .execute(
                "INSERT INTO observations
                   (event_id, source_event, occurred_at, session_id, native_session_id, provider,
                    ivar_version, feature, parent_feature, repo, origin, importance, attempt_id, body)
                 VALUES (?1, 'session.tool', ?2, '', ?3, 'claude-code', '', '', '', '', 'harness', ?4, '', ?5)",
                rusqlite::params![
                    format!("{session}-{at}-{body}"),
                    at,
                    session,
                    importance,
                    body.to_string()
                ],
            )
            .unwrap();
    }

    fn usage(&self, extra: &[&str]) -> Output {
        let mut args = vec!["--json", "context", "usage"];
        args.extend(extra);
        self.run(&args)
    }
}

fn now() -> String {
    ivar::domain::session::rfc3339_now()
}

fn days_ago(days: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    ivar::domain::session::rfc3339_from_epoch_secs((now - days * 86_400) as f64)
}

fn json_of(output: &Output) -> Value {
    serde_json::from_slice(&output.stdout).expect("usage prints json")
}

fn row<'a>(rows: &'a Value, name: &str) -> &'a Value {
    rows.as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == name)
        .unwrap_or_else(|| panic!("no row {name}: {rows}"))
}

#[test]
fn counts_skills_tools_servers_and_failures() {
    let fixture = Fixture::new();
    fixture.skill("used");
    fixture.skill("never");
    let added = fixture.run(&["mcp", "add", "search", "--command", "npx"]);
    assert!(added.status.success(), "{added:?}");
    fixture.run(&["sync"]);
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(fixture.root.join("ivar.json")).unwrap()).unwrap();
    let hall = manifest["name"].as_str().unwrap();
    let mcp = format!("mcp__{hall}-search__query");

    let skill = json!({"tool": "Skill", "input": {"skill": "used"}});
    fixture.observe("a", &now(), 2, &skill);
    fixture.observe("a", &now(), 2, &skill);
    fixture.observe("b", &now(), 2, &skill);
    fixture.observe("a", &now(), 2, &json!({"tool": mcp, "input": {}}));
    fixture.observe("b", &now(), 6, &json!({"tool": mcp, "input": {}}));
    fixture.observe(
        "b",
        &now(),
        6,
        &json!({"tool": "Bash", "input": {"command": "false"}}),
    );

    let output = fixture.usage(&[]);
    assert!(output.status.success(), "{output:?}");
    let report = json_of(&output);
    assert_eq!(report["schema"], "ivar.context.usage/1");

    let skills = report["skills"].as_array().unwrap();
    assert_eq!(
        skills[0]["name"], "never",
        "never used sorts first: {report}"
    );
    assert_eq!(skills[0]["invocations"], 0);
    assert_eq!(skills[0]["never_used"], true);
    assert!(skills[0]["bytes_per_invocation"].is_null());
    let used = skills.iter().find(|s| s["name"] == "used").unwrap();
    assert_eq!(used["invocations"], 3);
    assert_eq!(used["sessions"], 2);
    assert_eq!(used["never_used"], false);
    assert!(used["startup_bytes"].as_u64().unwrap() > 0);
    assert!(used["bytes_per_invocation"].as_f64().unwrap() > 0.0);
    assert!(used["last_used"].is_string());

    let servers = &report["servers"];
    let server = row(servers, "search");
    assert_eq!(server["calls"], 2);
    assert_eq!(server["sessions"], 2);
    assert_eq!(server["failures"], 1);
    let tools = &report["tools"];
    assert_eq!(row(tools, &mcp)["failures"], 1);
    assert_eq!(row(tools, "Bash")["failures"], 1);
    assert_eq!(row(tools, "Skill")["calls"], 3);
    assert_eq!(report["window"]["sessions"], 2);
    assert_eq!(report["window"]["calls"], 6);
    assert_eq!(report["window"]["retention_days"], 30);
    assert!(
        !report.to_string().contains("command"),
        "a call input is never shown"
    );
}

#[test]
fn since_excludes_older_calls_and_is_limited_to_retention() {
    let fixture = Fixture::new();
    let read = json!({"tool": "Read", "input": {}});
    fixture.observe("old", &days_ago(20), 2, &read);
    fixture.observe("new", &now(), 2, &read);

    let all = json_of(&fixture.usage(&[]));
    assert_eq!(all["window"]["calls"], 2);
    assert!(all["window"]["since_days"].is_null());

    let week = json_of(&fixture.usage(&["--since", "7d"]));
    assert_eq!(week["window"]["calls"], 1);
    assert_eq!(week["window"]["since_days"], 7);

    let output = fixture.usage(&["--since", "90d"]);
    assert!(output.status.success(), "{output:?}");
    let limited = json_of(&output);
    assert_eq!(limited["window"]["since_days"], 30);
    assert_eq!(limited["window"]["calls"], 2);
    assert_eq!(
        limited["warnings"][0]["code"],
        "context.usage_since_limited"
    );

    assert!(!fixture.usage(&["--since", "soon"]).status.success());
}

#[test]
fn without_memory_db_it_succeeds_and_says_why() {
    let fixture = Fixture::new();
    let _ = std::fs::remove_file(fixture.root.join(".ivar/memory.db"));
    let output = fixture.usage(&[]);
    assert!(output.status.success(), "{output:?}");
    let report = json_of(&output);
    assert_eq!(report["window"]["calls"], 0);
    assert_eq!(report["warnings"][0]["code"], "context.usage_no_memory");

    let text = fixture.run(&["context", "usage"]);
    assert!(text.status.success(), "{text:?}");
    assert!(String::from_utf8_lossy(&text.stderr).contains("no memory.db"));
}

#[test]
fn text_output_names_each_skill() {
    let fixture = Fixture::new();
    fixture.skill("quiet");
    fixture.observe("a", &now(), 2, &json!({"tool": "Read", "input": {}}));
    let output = fixture.run(&["context", "usage"]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("quiet: 0 invocations"), "{text}");
    assert!(text.contains("ratio never"), "{text}");
    assert!(text.contains("Read: 1 calls"), "{text}");
}

#[test]
fn detail_reports_unknown_history_without_a_rate() {
    let fixture = Fixture::new();
    fixture.skill("release");
    fixture.observe("session", &now(), 2, &json!({"tool": "Read", "input": {}}));
    let report = json_of(&fixture.usage(&["--detail"]));
    let skill = row(&report["skills"], "release");
    assert_eq!(skill["evidence"]["status"], "unknown");
    assert!(skill["evidence"]["rate"].is_null());
    assert!(skill["evidence"]["eligible"].is_null());
    assert!(!report.to_string().contains("body\n"));
    let text = fixture.run(&["context", "usage", "--detail"]);
    assert!(String::from_utf8_lossy(&text.stdout).contains("selection evidence: unknown"));
}

#[test]
fn json_schema_fields_are_fixed() {
    let fixture = Fixture::new();
    fixture.skill("one");
    fixture.observe("a", &now(), 2, &json!({"tool": "Read", "input": {}}));
    let report = json_of(&fixture.usage(&[]));
    let keys = |v: &Value| {
        let mut keys: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        keys
    };
    assert_eq!(
        keys(&report),
        ["ok", "schema", "servers", "skills", "tools", "window"].map(String::from)
    );
    assert_eq!(
        keys(&report["window"]),
        [
            "calls",
            "oldest",
            "retention_days",
            "sessions",
            "since_days"
        ]
        .map(String::from)
    );
    assert_eq!(
        keys(&report["skills"][0]),
        [
            "bytes_per_invocation",
            "id",
            "invocations",
            "last_used",
            "name",
            "never_used",
            "sessions",
            "startup_bytes"
        ]
        .map(String::from)
    );
    assert_eq!(
        keys(&report["tools"][0]),
        ["calls", "failures", "name", "sessions"].map(String::from)
    );
}
