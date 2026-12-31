#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::domain::provider::Provider;
use crate::infra::fs;
use camino::{Utf8Path, Utf8PathBuf};

fn setup() -> (tempfile::TempDir, Utf8PathBuf, Utf8PathBuf) {
    let (guard, hall) = crate::test_support::seeded_hall();
    let home = Utf8PathBuf::try_from(guard.path().join("home")).unwrap();
    fs::ensure_dir(&home).unwrap();
    let authored = home.join(".ivar/global/repo/skills/notes");
    let downloaded = home.join(".ivar/global/downloads/lint/aaaa");
    fs::ensure_dir(&authored).unwrap();
    fs::ensure_dir(&downloaded).unwrap();
    fs::write_text(&authored.join("SKILL.md"), "notes").unwrap();
    fs::write_text(&downloaded.join("SKILL.md"), "lint").unwrap();
    fs::ensure_dir(&home.join(".claude/skills")).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&authored, home.join(".claude/skills/notes")).unwrap();
        std::os::unix::fs::symlink(&downloaded, home.join(".claude/skills/lint")).unwrap();
    }
    (guard, hall, home)
}

fn allowed(hall: &Utf8Path, home: &Utf8Path, path: &Utf8Path) -> bool {
    allowed_at(hall, home, path)
}

fn allowed_at(cwd: &Utf8Path, home: &Utf8Path, path: &Utf8Path) -> bool {
    let payload =
        serde_json::json!({"cwd": cwd, "tool_name": "Write", "tool_input": {"file_path": path}});
    let outcome = guard_with_session(
        Provider::ClaudeCode,
        &payload.to_string(),
        None,
        None,
        Some(home),
    )
    .unwrap();
    let json: serde_json::Value = serde_json::from_str(&outcome.body).unwrap();
    json["hookSpecificOutput"]["permissionDecision"] == "allow"
}

#[test]
fn a_file_tool_writes_the_user_s_skills_and_nothing_else() {
    let (_guard, hall, home) = setup();
    let (session, _) = crate::test_support::open_session(&hall, None);
    for (path, expected) in [
        (".ivar/global/repo/skills/notes/SKILL.md", true),
        (".ivar/global/repo/skills/new/SKILL.md", true),
        (".claude/skills/notes/SKILL.md", true),
        (".claude/skills/lint/SKILL.md", false),
        (".claude/skills/by-hand/SKILL.md", false),
        (".ivar/global/settings/config.json", false),
        (".ivar/global/repo/.git/hooks/pre-commit", false),
        (".claude/settings.json", false),
        (".ivar/global/repo/skills/../../config.json", false),
        (
            ".ivar/global/repo/skills/notes/.claude/settings.json",
            false,
        ),
    ] {
        assert_eq!(allowed(&hall, &home, &home.join(path)), expected, "{path}");
        assert_eq!(
            allowed_at(&session, &home, &home.join(path)),
            expected,
            "{path} in session"
        );
    }
}

#[test]
fn a_denied_edit_of_a_downloaded_skill_says_how_to_make_it_the_user_s() {
    let (_guard, hall, home) = setup();
    let (session, _) = crate::test_support::open_session(&hall, None);
    for cwd in [&hall, &session] {
        let payload = serde_json::json!({"cwd": cwd, "tool_name": "Write", "tool_input": {"file_path": home.join(".claude/skills/lint/SKILL.md")}});
        let outcome = guard_with_session(
            Provider::ClaudeCode,
            &payload.to_string(),
            None,
            None,
            Some(&home),
        )
        .unwrap();
        assert!(outcome.body.contains("ivar skill detach -g lint"));
    }
    let ivar = home.join(".ivar");
    let moved = home.join("global-parent");
    fs::rename(&ivar, &moved).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&moved, &ivar).unwrap();
    let payload = serde_json::json!({"cwd": hall, "tool_name": "Write", "tool_input": {"file_path": home.join(".claude/skills/lint/SKILL.md")}});
    let outcome = guard_with_session(
        Provider::ClaudeCode,
        &payload.to_string(),
        None,
        None,
        Some(&home),
    )
    .unwrap();
    assert!(outcome.body.contains("ivar skill detach -g lint"));
}

#[test]
fn a_link_inside_a_skill_leads_no_write_out() {
    let (_guard, hall, home) = setup();
    let private = home.join("private");
    fs::ensure_dir(&private).unwrap();
    fs::write_text(&private.join("real.md"), "private").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(
            &private,
            home.join(".ivar/global/repo/skills/notes/private"),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            private.join("missing.md"),
            home.join(".ivar/global/repo/skills/notes/dangling"),
        )
        .unwrap();
    }
    assert!(!allowed(
        &hall,
        &home,
        &home.join(".ivar/global/repo/skills/notes/private/real.md")
    ));
    assert!(!allowed(
        &hall,
        &home,
        &home.join(".ivar/global/repo/skills/notes/dangling")
    ));
}

#[test]
fn a_link_in_the_place_of_the_skills_opens_nothing() {
    let (_guard, hall, home) = setup();
    let skills = home.join(".ivar/global/repo/skills");
    fs::remove_path(&skills).unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&hall, &skills).unwrap();
    }
    assert!(!allowed(
        &hall,
        &home,
        &home.join(".ivar/global/repo/skills/adapter.rs")
    ));
    fs::remove_file(&skills).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(home.join("missing-place"), &skills).unwrap();
    assert!(!allowed(
        &hall,
        &home,
        &home.join(".ivar/global/repo/skills/new/SKILL.md")
    ));
}

#[test]
fn a_home_reached_through_a_link_is_the_same_home() {
    let (_guard, hall, home) = setup();
    let alias = home.parent().unwrap().join("home-alias");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&home, &alias).unwrap();
    assert!(allowed(
        &hall,
        &alias,
        &home.join(".ivar/global/repo/skills/notes/SKILL.md")
    ));
}

#[test]
fn without_a_home_directory_nothing_opens() {
    let (_guard, hall, home) = setup();
    let payload = serde_json::json!({
        "cwd": hall,
        "tool_name": "Write",
        "tool_input": {"file_path": home.join(".ivar/global/repo/skills/notes/SKILL.md")},
    });
    let outcome =
        guard_with_session(Provider::ClaudeCode, &payload.to_string(), None, None, None).unwrap();
    let json: serde_json::Value = serde_json::from_str(&outcome.body).unwrap();
    assert_eq!(json["hookSpecificOutput"]["permissionDecision"], "deny");
}

#[test]
fn every_file_of_a_call_is_judged() {
    let (_guard, hall, home) = setup();
    let skill = home.join(".ivar/global/repo/skills/notes/SKILL.md");
    let hall_file = hall.join("adapter.rs");
    let home_file = home.join("ordinary.txt");
    let allowed_patch = |paths: &[&Utf8Path]| {
        let lines = paths
            .iter()
            .map(|path| format!("*** Add File: {path}\n+x"))
            .collect::<Vec<_>>()
            .join("\n");
        let payload = serde_json::json!({
            "cwd": hall,
            "tool_name": "apply_patch",
            "tool_input": {"command": format!("*** Begin Patch\n{lines}\n*** End Patch")},
        });
        let outcome = guard_with_session(
            Provider::Codex,
            &payload.to_string(),
            None,
            None,
            Some(&home),
        )
        .unwrap();
        let json: serde_json::Value = serde_json::from_str(&outcome.body).unwrap();
        json.pointer("/hookSpecificOutput/permissionDecision")
            .is_none()
    };
    assert!(!allowed_patch(&[skill.as_path(), home_file.as_path()]));
    assert!(allowed_patch(&[skill.as_path(), hall_file.as_path()]));
    assert!(allowed_patch(&[hall_file.as_path(), skill.as_path()]));
}

#[test]
fn a_manifest_in_the_global_folder_opens_nothing() {
    let (_guard, hall, home) = setup();
    let downloaded = home.join(".ivar/global/downloads/lint/aaaa");
    let repo = home.join(".ivar/global/repo");
    fs::write_text(&downloaded.join("ivar.json"), "{}").unwrap();
    fs::write_text(&repo.join("ivar.json"), "{}").unwrap();
    assert!(!allowed(&hall, &home, &downloaded.join("SKILL.md")));
    assert!(!allowed(&hall, &home, &repo.join("README.md")));
}

#[test]
fn other_letters_are_the_same_folder_only_where_the_disk_says_so() {
    let (_guard, hall, home) = setup();
    let alias = home.join(".ivar/global/repo/Skills/notes/SKILL.md");
    let same_entry = fs::is_same_entry(
        &home.join(".ivar/global/repo/skills/notes/SKILL.md"),
        &alias,
    )
    .unwrap_or(false);
    assert_eq!(allowed(&hall, &home, &alias), same_entry);
}

#[test]
fn a_session_can_settle_a_conflict_of_the_global_skills() {
    let (_guard, hall, home) = setup();
    let (session, _) = crate::test_support::open_session(&hall, None);
    let command = format!(
        "git -C {}/.ivar/global/repo restore --source=origin/HEAD --staged --worktree -- ':(literal)skills/notes' ':(exclude,literal)skills/notes/.env' && git -C {home}/.ivar/global/repo ls-files -z --deleted -- ':(literal)skills/notes' ':(exclude,literal)skills/notes/.env' | git -C {home}/.ivar/global/repo checkout-index -z --stdin && ivar skill sync -g",
        home
    );
    let payload = serde_json::json!({
        "cwd": session,
        "tool_name": "Bash",
        "tool_input": {"command": command},
    });
    let outcome = guard_with_session(
        Provider::ClaudeCode,
        &payload.to_string(),
        None,
        None,
        Some(&home),
    )
    .unwrap();
    let json: serde_json::Value = serde_json::from_str(&outcome.body).unwrap();
    assert_eq!(json["hookSpecificOutput"]["permissionDecision"], "allow");
}

#[test]
fn a_denial_outside_a_session_names_no_folder_in_the_skills() {
    let (_guard, hall, home) = setup();
    let payload = serde_json::json!({
        "cwd": hall,
        "tool_name": "Write",
        "tool_input": {"file_path": home.join(".claude/settings.json")},
    });
    let outcome = guard_with_session(
        Provider::ClaudeCode,
        &payload.to_string(),
        None,
        None,
        Some(&home),
    )
    .unwrap();
    assert!(!outcome.body.contains(".ivar/global/repo/skills"));
}
