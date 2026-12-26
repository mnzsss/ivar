//! Context usage inferred from captured sessions and plugin hooks.

use super::*;

/// One `session.tool` observation per session, sessions `from..from + count`,
/// each with `body`, recorded now.
pub(super) fn observe(fixture: &Fixture, from: usize, count: usize, body: &str) {
    observe_at(
        fixture,
        from,
        count,
        body,
        &ivar::domain::session::rfc3339_now(),
    );
}

fn observe_at(fixture: &Fixture, from: usize, count: usize, body: &str, at: &str) {
    let db =
        ivar::store::memory::db::MemoryDb::open(fixture.root.join(".ivar/memory.db").as_std_path())
            .unwrap();
    for n in from..from + count {
        db.conn()
            .execute(
                "INSERT INTO observations
                   (event_id, source_event, occurred_at, session_id, native_session_id, provider,
                    ivar_version, feature, parent_feature, repo, origin, importance, attempt_id, body)
                 VALUES (?1, 'session.tool', ?2, '', ?3, 'claude-code', '', '', '', '', 'harness', 1, '', ?4)",
                rusqlite::params![
                    format!("unused-{n}-{}-{at}", body.len()),
                    at,
                    format!("native-{n}"),
                    body
                ],
            )
            .unwrap();
    }
}

fn hall_name(fixture: &Fixture) -> String {
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(fixture.root.join("ivar.json")).unwrap()).unwrap();
    manifest["name"].as_str().unwrap().to_owned()
}

fn unused_subjects(doctor: &Value) -> Vec<String> {
    findings(doctor, "context.unused")
        .iter()
        .map(|f| f["subject"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn loaded_servers_and_skills_no_observed_session_used_are_unused() {
    let fixture = Fixture::new("claude-code");
    for server in ["used", "codex-only", "idle"] {
        let added = fixture.run(&["mcp", "add", server, "--command", "npx"]);
        assert!(added.status.success(), "{added:?}");
    }
    for skill in ["mine", "idle-skill"] {
        fixture.write(
            &fixture.root.join(format!(".ivar/skills/{skill}/SKILL.md")),
            &format!("---\nname: {skill}\ndescription: hall skill\n---\nbody\n"),
        );
    }
    fixture.run(&["sync"]);
    let hall = hall_name(&fixture);
    let claude = format!("mcp__{hall}-used__search");
    let codex = format!("mcp__{hall}-codex-only__search").replace('-', "_");
    observe(
        &fixture,
        0,
        5,
        &json!({"tool": claude, "input": {}}).to_string(),
    );
    observe(
        &fixture,
        5,
        4,
        &json!({"tool": "Skill", "input": {"skill": "mine"}}).to_string(),
    );

    let (_, doctor) = fixture.doctor(&[]);
    assert!(
        unused_subjects(&doctor).is_empty(),
        "9 sessions say nothing: {doctor}"
    );

    // A capture truncated after its tool field still identifies the call.
    observe(
        &fixture,
        9,
        1,
        &format!(r#"{{"tool":"{codex}","input":{{"large":"…"#),
    );
    let (_, doctor) = fixture.doctor(&[]);

    let subjects = unused_subjects(&doctor);
    assert!(
        subjects.contains(&"tool_schema:idle".to_owned()),
        "{doctor}"
    );
    assert!(
        !subjects.contains(&"tool_schema:used".to_owned()),
        "{doctor}"
    );
    assert!(
        !subjects.contains(&"tool_schema:codex-only".to_owned()),
        "{doctor}"
    );
    assert!(
        subjects.iter().any(|s| s.contains("/idle-skill/SKILL.md")),
        "{doctor}"
    );
    assert!(
        !subjects.iter().any(|s| s.contains("/mine/SKILL.md")),
        "{doctor}"
    );
    for finding in findings(&doctor, "context.unused") {
        assert_eq!(finding["severity"], "info");
        assert_eq!(finding["evidence"]["numbers"]["sessions"], 10);
        assert_eq!(finding["evidence"]["numbers"]["calls"], 0);
        assert_eq!(finding["suppressible"], true);
    }
}

#[test]
fn sessions_past_retention_neither_count_nor_hide_a_source() {
    let fixture = Fixture::new("claude-code");
    let added = fixture.run(&["mcp", "add", "idle", "--command", "npx"]);
    assert!(added.status.success(), "{added:?}");
    fixture.run(&["sync"]);
    let hall = hall_name(&fixture);
    let call = json!({"tool": format!("mcp__{hall}-idle__search"), "input": {}}).to_string();
    // Expired sessions that called the server: they neither reach the
    // threshold nor mark it used.
    observe_at(&fixture, 0, 10, &call, "2000-01-01T00:00:00Z");

    let (_, doctor) = fixture.doctor(&[]);
    assert!(
        unused_subjects(&doctor).is_empty(),
        "expired only: {doctor}"
    );

    observe(
        &fixture,
        10,
        10,
        &json!({"tool": "Read", "input": {}}).to_string(),
    );
    let (_, doctor) = fixture.doctor(&[]);
    assert!(
        unused_subjects(&doctor).contains(&"tool_schema:idle".to_owned()),
        "{doctor}"
    );
    let idle = findings(&doctor, "context.unused")
        .into_iter()
        .find(|f| f["subject"] == "tool_schema:idle")
        .unwrap();
    assert_eq!(idle["evidence"]["numbers"]["sessions"], 10);
}

fn capture_tool(fixture: &Fixture, session: usize, tool: &str, input: &Value) {
    fixture
        .command(&["memory", "capture", "--provider", "claude-code"])
        .env("IVAR_HALL", &fixture.root)
        .write_stdin(
            json!({
                "hook_event_name": "PostToolUse",
                "session_id": format!("hook-{session}"),
                "cwd": fixture.root,
                "tool_name": tool,
                "tool_input": input,
                "tool_response": {},
            })
            .to_string(),
        )
        .assert()
        .success();
    fixture.command(&["memory", "status"]).assert().success();
}

fn enable_review_plugins(fixture: &Fixture) -> [Utf8PathBuf; 2] {
    let mut enabled = serde_json::Map::new();
    let mut installed = serde_json::Map::new();
    let paths = ["first", "second"].map(|name| {
        let id = format!("{name}@marketplace");
        let root = fixture.home.join(format!("plugins/{name}/1.0"));
        let skill = root.join("skills/review/SKILL.md");
        fixture.write(&skill, SKILL);
        enabled.insert(id.clone(), json!(true));
        installed.insert(id, json!([{ "installPath": root }]));
        skill
    });
    fixture.write(
        &fixture.home.join(".claude/settings.json"),
        &json!({ "enabledPlugins": enabled }).to_string(),
    );
    fixture.write(
        &fixture.home.join(".claude/plugins/installed_plugins.json"),
        &json!({ "plugins": installed }).to_string(),
    );
    paths
}

#[test]
fn a_plain_bash_cat_read_is_seen_by_doctor() {
    for home_relative in [false, true] {
        check_bash_cat_read(home_relative);
    }
}

fn check_bash_cat_read(home_relative: bool) {
    let fixture = Fixture::new("claude-code");
    let [first, _] = enable_review_plugins(&fixture);
    let operand = if home_relative {
        format!("~/{}", first.strip_prefix(&fixture.home).unwrap())
    } else {
        format!("'{first}'")
    };
    observe(&fixture, 0, 9, r#"{"tool":"Read"}"#);
    capture_tool(
        &fixture,
        9,
        "Bash",
        &json!({ "command": format!("cat {operand}") }),
    );

    let (_, doctor) = fixture.doctor(&[]);
    let subjects = unused_subjects(&doctor);
    assert!(!subjects.iter().any(|s| s.contains("/first/")), "{doctor}");
    assert!(subjects.iter().any(|s| s.contains("/second/")), "{doctor}");

    observe(
        &fixture,
        10,
        1,
        r#"{"tool":"Read","path":"~/plugins/second/1.0/skills/review/SKILL.md"}"#,
    );
    let (_, doctor) = fixture.doctor(&[]);
    assert!(
        !unused_subjects(&doctor)
            .iter()
            .any(|s| s.contains("/second/")),
        "{doctor}"
    );
}

#[test]
fn a_qualified_skill_call_marks_only_the_named_plugin() {
    let fixture = Fixture::new("claude-code");
    enable_review_plugins(&fixture);
    observe(&fixture, 0, 9, r#"{"tool":"Read"}"#);
    capture_tool(&fixture, 9, "Skill", &json!({ "skill": "first:review" }));

    let (_, doctor) = fixture.doctor(&[]);
    let subjects = unused_subjects(&doctor);
    assert!(!subjects.iter().any(|s| s.contains("/first/")), "{doctor}");
    assert!(subjects.iter().any(|s| s.contains("/second/")), "{doctor}");
}

#[test]
fn unrelated_tool_arguments_and_results_do_not_count_as_calls() {
    let fixture = Fixture::new("claude-code");
    fixture
        .command(&["mcp", "add", "idle", "--command", "npx"])
        .assert()
        .success();
    fixture.write(&fixture.root.join(".ivar/skills/idle/SKILL.md"), SKILL);
    fixture.run(&["sync"]);
    let mcp = format!("mcp__{}-idle__search", hall_name(&fixture));
    observe(
        &fixture,
        0,
        10,
        &json!({
            "tool": "Unrelated",
            "input": { "skill": "idle", "tool": mcp },
            "result": mcp,
        })
        .to_string(),
    );

    let (_, doctor) = fixture.doctor(&[]);
    let subjects = unused_subjects(&doctor);
    assert!(
        subjects.contains(&"tool_schema:idle".to_owned()),
        "{doctor}"
    );
    assert!(
        subjects.iter().any(|s| s.contains("/idle/SKILL.md")),
        "{doctor}"
    );
}

#[test]
fn a_read_of_one_known_copy_marks_both_copies_used() {
    let fixture = Fixture::new("claude-code");
    install_twice(&fixture);
    observe(&fixture, 0, 10, r#"{"tool":"Read"}"#);
    let (_, doctor) = fixture.doctor(&[]);
    assert_eq!(
        unused_subjects(&doctor)
            .iter()
            .filter(|s| s.contains("/shared/SKILL.md"))
            .count(),
        1,
        "{doctor}"
    );

    capture_tool(
        &fixture,
        10,
        "Read",
        &json!({ "file_path": fixture.home.join(".codex/skills/shared/SKILL.md") }),
    );

    let (_, doctor) = fixture.doctor(&[]);
    let subjects = unused_subjects(&doctor);
    assert!(
        !subjects.iter().any(|s| s.contains("/shared/SKILL.md")),
        "{doctor}"
    );
}

fn skill_with(name: &str, extra: &str) -> String {
    format!("---\nname: {name}\ndescription: a skill\n{extra}---\nDo the thing.\n")
}

#[test]
fn a_skill_a_plugin_session_start_hook_names_is_not_unused() {
    let fixture = Fixture::new("claude-code");
    let [first, _] = enable_review_plugins(&fixture);
    let root = first.parent().unwrap().parent().unwrap().parent().unwrap();
    fixture.write(
        &root.join("skills/sibling/SKILL.md"),
        &skill_with("sibling", ""),
    );
    fixture.write(
        &root.join("hooks/hooks.json"),
        &json!({"hooks": {"SessionStart": [{"hooks": [{
            "type": "command",
            "command": "cat ${CLAUDE_PLUGIN_ROOT}/skills/review/SKILL.md",
        }]}]}})
        .to_string(),
    );
    observe(&fixture, 0, 10, r#"{"tool":"Read"}"#);

    let (_, doctor) = fixture.doctor(&[]);
    let subjects = unused_subjects(&doctor);
    assert!(
        !subjects
            .iter()
            .any(|s| s.contains("/first/1.0/skills/review/")),
        "{doctor}"
    );
    assert!(
        subjects
            .iter()
            .any(|s| s.contains("/first/1.0/skills/sibling/")),
        "{doctor}"
    );
    assert!(subjects.iter().any(|s| s.contains("/second/")), "{doctor}");
}

#[test]
fn a_skill_a_settings_hook_names_is_not_unused() {
    let fixture = Fixture::new("claude-code");
    fixture.write(
        &fixture.home.join(".claude/skills/hooked/SKILL.md"),
        &skill_with("hooked", ""),
    );
    fixture.write(
        &fixture.home.join(".claude/skills/idle/SKILL.md"),
        &skill_with("idle", ""),
    );
    fixture.write(
        &fixture.home.join(".claude/settings.json"),
        &json!({"hooks": {"SessionStart": [{"hooks": [{
            "type": "command",
            "command": "cat ~/.claude/skills/hooked/SKILL.md",
        }]}]}})
        .to_string(),
    );
    observe(&fixture, 0, 10, r#"{"tool":"Read"}"#);

    let (_, doctor) = fixture.doctor(&[]);
    let subjects = unused_subjects(&doctor);
    assert!(!subjects.iter().any(|s| s.contains("/hooked/")), "{doctor}");
    assert!(subjects.iter().any(|s| s.contains("/idle/")), "{doctor}");
}

#[test]
fn a_declared_mcp_tool_marks_a_skill_used_but_a_declared_bash_does_not() {
    let fixture = Fixture::new("claude-code");
    for (name, uses) in [
        ("srv-skill", "uses: [\"mcp__srv__*\"]\n"),
        ("bash-skill", "uses: [Bash, \"mcp__*\"]\n"),
    ] {
        fixture.write(
            &fixture.home.join(format!(".claude/skills/{name}/SKILL.md")),
            &skill_with(name, uses),
        );
    }
    observe(&fixture, 0, 5, r#"{"tool":"mcp__srv__search","input":{}}"#);
    observe(
        &fixture,
        5,
        5,
        r#"{"tool":"Bash","input":{"command":"ls"}}"#,
    );

    let (_, doctor) = fixture.doctor(&[]);
    let subjects = unused_subjects(&doctor);
    assert!(
        !subjects.iter().any(|s| s.contains("/srv-skill/")),
        "{doctor}"
    );
    assert!(
        subjects.iter().any(|s| s.contains("/bash-skill/")),
        "{doctor}"
    );
}
