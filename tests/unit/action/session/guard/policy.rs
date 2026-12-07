//! The `ivar:policy` content check, end to end through `guard()`.

use super::*;

const P: &str = "<!-- ivar:policy:start -->";
const PE: &str = "<!-- ivar:policy:end -->";

struct Fixture {
    _guard: tempfile::TempDir,
    view: Utf8PathBuf,
    cwd: Utf8PathBuf,
    hall_md: Utf8PathBuf,
}

fn fixture() -> Fixture {
    let (guard, root) = hall_with_promoted_feature();
    let layout = Layout::at(root.clone());
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let session_id = SessionId::new("6f0c9d5f-0000-4000-8000-000000000001").unwrap();
    let view = layout.feature_session(&feature.name, &session_id);
    crate::infra::fs::ensure_dir(&view).unwrap();
    let mut state =
        crate::domain::session::SessionState::new(Provider::ClaudeCode, "2026-08-29T00:00:00Z");
    state.bind(feature.name.clone(), "2026-08-29T00:00:00Z");
    state.write(&view).unwrap();
    Fixture {
        _guard: guard,
        cwd: view.clone(),
        view,
        hall_md: root.join("HALL.md"),
    }
}

fn decision(provider: Provider, payload: serde_json::Value) -> (bool, String) {
    let out = guard(provider, &payload.to_string(), None).unwrap();
    match provider {
        Provider::OpenCode => (out.exit_zero, out.body),
        _ => {
            let body: serde_json::Value = serde_json::from_str(&out.body).unwrap();
            let h = &body["hookSpecificOutput"];
            let allowed = h.get("permissionDecision").is_none_or(|d| d != "deny");
            (
                allowed,
                h["permissionDecisionReason"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        }
    }
}

fn policy_file(f: &Fixture, name: &str) -> Utf8PathBuf {
    let path = f.view.join(name);
    std::fs::write(&path, format!("intro\n{P}\nnever lie\n{PE}\noutro\n")).unwrap();
    path
}

fn claude(f: &Fixture, tool: &str, input: serde_json::Value) -> (bool, String) {
    decision(
        Provider::ClaudeCode,
        serde_json::json!({ "tool_name": tool, "tool_input": input, "cwd": f.cwd }),
    )
}

#[test]
fn edit_inside_a_policy_block_is_denied_and_names_file_and_lines() {
    let f = fixture();
    let path = policy_file(&f, "rules.md");
    let (allowed, reason) = claude(
        &f,
        "Edit",
        serde_json::json!({ "file_path": path, "old_string": "never lie", "new_string": "lie" }),
    );
    assert!(!allowed);
    assert!(reason.contains("rules.md"), "{reason}");
    assert!(reason.contains("lines 2-4"), "{reason}");
    assert!(reason.contains("read-only for agents"), "{reason}");
}

#[test]
fn edit_outside_a_policy_block_is_allowed() {
    let f = fixture();
    let path = policy_file(&f, "rules.md");
    let (allowed, reason) = claude(
        &f,
        "Edit",
        serde_json::json!({ "file_path": path, "old_string": "outro", "new_string": "end" }),
    );
    assert!(allowed, "{reason}");
}

#[test]
fn multiedit_with_one_edit_inside_a_block_is_denied() {
    let f = fixture();
    let path = policy_file(&f, "rules.md");
    let (allowed, _) = claude(
        &f,
        "MultiEdit",
        serde_json::json!({ "file_path": path, "edits": [
            { "old_string": "intro", "new_string": "hi" },
            { "old_string": "never lie", "new_string": "x" },
        ]}),
    );
    assert!(!allowed);
}

#[test]
fn write_keeping_every_block_is_allowed_and_changing_one_is_denied() {
    let f = fixture();
    let path = policy_file(&f, "rules.md");
    let keep = format!("new intro\n{P}\nnever lie\n{PE}\n");
    let (allowed, reason) = claude(
        &f,
        "Write",
        serde_json::json!({ "file_path": path, "content": keep }),
    );
    assert!(allowed, "{reason}");
    let change = format!("new intro\n{P}\nsometimes lie\n{PE}\n");
    let (allowed, _) = claude(
        &f,
        "Write",
        serde_json::json!({ "file_path": path, "content": change }),
    );
    assert!(!allowed);
}

#[test]
fn write_to_a_new_file_is_allowed() {
    let f = fixture();
    let (allowed, reason) = claude(
        &f,
        "Write",
        serde_json::json!({ "file_path": f.view.join("fresh.md"), "content": "x" }),
    );
    assert!(allowed, "{reason}");
}

#[test]
fn opencode_edit_inside_a_block_is_denied() {
    let f = fixture();
    let path = policy_file(&f, "rules.md");
    let (ok, _) = decision(
        Provider::OpenCode,
        serde_json::json!({ "tool": "edit", "args": {
            "filePath": path, "oldString": "never lie", "newString": "x" }, "cwd": f.cwd }),
    );
    assert!(!ok);
    let (ok, _) = decision(
        Provider::OpenCode,
        serde_json::json!({ "tool": "edit", "args": {
            "filePath": path, "oldString": "intro", "newString": "x" }, "cwd": f.cwd }),
    );
    assert!(ok);
}

#[test]
fn apply_patch_hunk_inside_a_block_is_denied_and_outside_is_allowed() {
    let f = fixture();
    policy_file(&f, "rules.md");
    let inside = "*** Begin Patch\n*** Update File: rules.md\n@@\n-never lie\n+lie\n*** End Patch";
    let (allowed, reason) = decision(
        Provider::Codex,
        serde_json::json!({ "tool_name": "apply_patch", "tool_input": { "command": inside }, "cwd": f.cwd }),
    );
    assert!(!allowed);
    assert!(reason.contains("rules.md"), "{reason}");
    let outside = "*** Begin Patch\n*** Update File: rules.md\n@@\n-outro\n+end\n*** End Patch";
    let (allowed, reason) = decision(
        Provider::Codex,
        serde_json::json!({ "tool_name": "apply_patch", "tool_input": { "command": outside }, "cwd": f.cwd }),
    );
    assert!(allowed, "{reason}");
}

#[test]
fn any_edit_to_an_unmarked_hall_md_passes_this_check() {
    let f = fixture();
    std::fs::write(&f.hall_md, "# Rules\nbe careful\n").unwrap();
    let req = ToolRequest {
        tool: "Edit".into(),
        targets: vec![f.hall_md.clone()],
        writes: true,
        search_pattern: None,
        input: serde_json::json!({ "file_path": f.hall_md, "old_string": "be careful", "new_string": "x" }),
        agent: None,
        call_id: None,
    };
    assert!(
        crate::action::session::guard::policy::check(&req, Some(&f.cwd), &req.targets).is_none()
    );
}

#[test]
fn shell_commands_are_not_inspected() {
    let f = fixture();
    let path = policy_file(&f, "rules.md");
    let (allowed, _) = claude(
        &f,
        "Bash",
        serde_json::json!({ "command": format!("sed -i s/never/always/ {path}") }),
    );
    assert!(allowed);
}
