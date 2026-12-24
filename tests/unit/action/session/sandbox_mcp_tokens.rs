#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::action::session::guard::WritableSet;
use crate::action::session::sandbox::Sandbox;
use crate::domain::name::SessionId;
use crate::domain::provider::Provider;
use crate::store::layout::Layout;
use crate::test_support::canonical_temp_dir;

/// A hall holding an `mcp.env`, with the guard's set and the sandbox of a
/// discovery session in it.
fn session_sandbox(id: &str) -> (tempfile::TempDir, Layout, WritableSet, Sandbox) {
    let (guard, root) = canonical_temp_dir();
    let layout = Layout::at(root);
    let id = SessionId::new(id).unwrap();
    let view_dir = layout.discovery_session(&id);
    crate::infra::fs::ensure_dir(&view_dir).unwrap();
    crate::infra::fs::ensure_dir(&layout.secrets_dir()).unwrap();
    crate::infra::fs::write_text(&layout.mcp_secrets_env(), "").unwrap();

    let set = WritableSet::from_discovery(&layout, &view_dir).unwrap();
    let sandbox =
        Sandbox::from_writable_set(&set, &layout, None, Provider::ClaudeCode, &id).unwrap();
    (guard, layout, set, sandbox)
}

#[test]
fn the_mcp_token_directory_is_a_sandbox_root() {
    let (_guard, layout, _set, sandbox) = session_sandbox("6f0c9d5f-0000-4000-8000-000000000031");

    assert!(
        sandbox.roots().contains(&layout.mcp_tokens_dir()),
        "missing token dir: {:?}",
        sandbox.roots()
    );
}

#[test]
fn nothing_else_under_the_secrets_dir_is_a_sandbox_root() {
    let (_guard, layout, _set, sandbox) = session_sandbox("6f0c9d5f-0000-4000-8000-000000000032");

    // `mcp.env` starts with a root that is the file or any directory above it.
    assert!(
        !sandbox.roots().iter().any(|root| {
            layout.mcp_secrets_env().starts_with(root)
                || (root.starts_with(layout.secrets_dir()) && *root != layout.mcp_tokens_dir())
        }),
        "a sandbox root reaches into the secrets: {:?}",
        sandbox.roots()
    );
}

#[test]
fn the_guard_still_refuses_a_file_tool_on_the_token_directory() {
    let (_guard, layout, set, _sandbox) = session_sandbox("6f0c9d5f-0000-4000-8000-000000000033");

    assert!(!set.allows(&layout.mcp_tokens_dir().join("linear.json")));
}

#[cfg(target_os = "linux")]
#[test]
fn a_sandboxed_process_renews_a_token_but_cannot_write_mcp_env() {
    if !crate::action::session::sandbox::landlock_available() {
        return;
    }
    let (_guard, layout, _set, sandbox) = session_sandbox("6f0c9d5f-0000-4000-8000-000000000034");
    let lock = layout.mcp_tokens_dir().join("linear.lock");
    let token = layout.mcp_tokens_dir().join("linear.json");
    let env = layout.mcp_secrets_env();

    // Landlock restricts the calling thread, so apply it on a throwaway one.
    let (locked, renewed, env_write) = std::thread::spawn(move || {
        sandbox.apply().unwrap();
        (
            crate::infra::fs::lock_exclusive(&lock).map(drop),
            crate::infra::fs::write_sensitive_atomic(&token, b"{}").and_then(|()| {
                crate::infra::fs::write_sensitive_atomic(&token, b"{\"renewed\":true}")
            }),
            crate::infra::fs::write_sensitive_atomic(&env, b"A=1"),
        )
    })
    .join()
    .unwrap();

    locked.unwrap();
    renewed.unwrap();
    assert!(
        env_write.is_err(),
        "mcp.env was writable inside the sandbox"
    );
}

#[test]
fn the_mcp_health_directory_is_a_sandbox_root_and_the_guard_still_refuses_it() {
    let (_guard, layout, set, sandbox) = session_sandbox("6f0c9d5f-0000-4000-8000-000000000035");

    assert!(
        sandbox.roots().contains(&layout.mcp_health_dir()),
        "missing health dir: {:?}",
        sandbox.roots()
    );
    assert!(!set.allows(&layout.mcp_health_dir().join("any.json")));
}

#[test]
fn the_workflow_state_directory_is_a_sandbox_root_and_the_guard_still_refuses_it() {
    let (_guard, layout, set, sandbox) = session_sandbox("6f0c9d5f-0000-4000-8000-000000000036");
    let neighbor = layout.ivar_dir().join("workflow-neighbor");

    assert!(
        sandbox.roots().contains(&layout.workflow_state_dir()),
        "missing workflow state dir: {:?}",
        sandbox.roots()
    );
    assert!(!set.allows(&layout.workflow_state_dir().join("state.json")));
    assert!(!set.allows(&neighbor.join("state.json")));
    assert!(
        !sandbox
            .roots()
            .iter()
            .any(|root| neighbor.starts_with(root) || layout.mcp_secrets_env().starts_with(root)),
        "a sandbox root reaches the neighbor or the secrets: {:?}",
        sandbox.roots()
    );
}

#[test]
fn the_staging_folder_of_skills_is_a_sandbox_root_and_the_guard_still_refuses_it() {
    let (_guard, layout, set, sandbox) = session_sandbox("6f0c9d5f-0000-4000-8000-000000000038");
    let neighbor = layout.ivar_dir().join("skills-staging-neighbor");

    assert!(layout.skills_staging().is_dir());
    assert!(
        sandbox.roots().contains(&layout.skills_staging()),
        "missing staging dir: {:?}",
        sandbox.roots()
    );
    assert!(!set.allows(&layout.skills_staging().join("x/SKILL.md")));
    assert!(
        !sandbox
            .roots()
            .iter()
            .any(|root| neighbor.starts_with(root)),
        "a sandbox root reaches the neighbor: {:?}",
        sandbox.roots()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_sandboxed_process_updates_the_workflow_state_but_not_its_neighbor() {
    if !crate::action::session::sandbox::landlock_available() {
        return;
    }
    let (_guard, layout, _set, sandbox) = session_sandbox("6f0c9d5f-0000-4000-8000-000000000037");
    let state = layout.workflow_state_dir().join("state.json");
    let lock = layout.workflow_state_dir().join("state.lock");
    let neighbor = layout.ivar_dir().join("workflow-neighbor.json");

    let (locked, written, refused) = std::thread::spawn(move || {
        sandbox.apply().unwrap();
        (
            crate::infra::fs::lock_exclusive(&lock).map(drop),
            crate::infra::fs::write_atomic(&state, b"{}")
                .and_then(|()| crate::infra::fs::write_atomic(&state, b"{\"v\":1}")),
            crate::infra::fs::write_atomic(&neighbor, b"{}"),
        )
    })
    .join()
    .unwrap();

    locked.unwrap();
    written.unwrap();
    assert!(refused.is_err(), "a neighbor of the state dir was writable");
}
