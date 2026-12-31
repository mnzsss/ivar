#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use crate::action::global::{Global, folders_to_write};
use crate::action::skill::create::CreateInput;
use crate::domain::provider::Provider;
use crate::infra::fs;
use crate::test_support::canonical_temp_dir;
use std::collections::BTreeSet;

#[test]
fn a_sandboxed_process_changes_the_global_skills_and_nothing_else_at_home() {
    if !landlock_available() {
        return;
    }
    let (_guard, home) = canonical_temp_dir();
    let ctx = crate::action::Ctx::new(home.clone()).with_home(Some(home.clone()));
    let mut global = Global::write(&ctx).unwrap();
    global.config.providers = BTreeSet::from([Provider::ClaudeCode]);
    crate::store::global::write_config(&global.layout, &global.config).unwrap();
    drop(global);
    let roots = folders_to_write(&ctx).unwrap();
    let sandbox = Sandbox::from_roots(
        roots
            .into_iter()
            .chain([Utf8PathBuf::from("/dev/null")])
            .collect(),
    );
    let outside = home.join("elsewhere.txt");
    let thread_home = home.clone();
    let outside_write_failed = std::thread::spawn(move || {
        let status = sandbox.apply().unwrap();
        if matches!(status, SandboxStatus::Unavailable { .. }) {
            return false;
        }
        let thread_ctx =
            crate::action::Ctx::new(thread_home.clone()).with_home(Some(thread_home.clone()));
        crate::action::global::create(
            &thread_ctx,
            &CreateInput {
                id: "notes".to_owned(),
                description: "Take notes".to_owned(),
                hall: false,
            },
        )
        .unwrap();
        fs::write_text(&thread_home.join("elsewhere.txt"), "blocked").is_err()
    })
    .join()
    .unwrap();
    assert!(outside_write_failed);
    assert!(home.join(".claude/skills/notes/SKILL.md").exists());
    assert!(!outside.exists());
}

#[test]
fn an_active_profile_without_skills_grants_agent_folders_but_excludes_profile_state() {
    use serde_json::json;

    let (_guard, home) = canonical_temp_dir();
    let ctx = crate::action::Ctx::new(home.clone()).with_home(Some(home.clone()));
    let mut global = Global::write(&ctx).unwrap();
    global.config.providers = BTreeSet::from([Provider::ClaudeCode, Provider::Codex]);
    crate::store::global::write_config(&global.layout, &global.config).unwrap();
    let profile = global.layout.root().join("profile");
    let repo = global.layout.repo();
    drop(global);

    let id = "0b0f6a3e-2f0a-4c1d-9a55-4f6f1f0a7c11";
    let oid = "a".repeat(40);
    let identity = format!("origin-sha256:{}", "b".repeat(64));
    let folder = profile.join(format!("receipts/{id}"));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("receipt.json"),
        json!({"schema":1,"receipt_id":id,"repo_identity":identity,"oid":oid,
            "prior_receipt_id":null,"operation":"apply","targets":[]})
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        profile.join("active.json"),
        json!({"schema":1,"transaction_id":"t1",
            "active":{"repo_identity":identity,"oid":oid,"receipt_id":id}})
        .to_string(),
    )
    .unwrap();

    let layout = crate::store::layout::GlobalLayout::at(&home);
    assert!(crate::store::harness_profile::state::restricted(&layout));
    let mut roots = Vec::new();
    for dir in folders_to_write(&ctx).unwrap() {
        split_around_profile(&dir, &profile, &mut roots);
    }
    assert!(roots.contains(&repo));
    assert!(roots.contains(&home.join(".claude/skills")));
    assert!(roots.contains(&home.join(".agents/skills")));
    assert!(
        roots
            .iter()
            .all(|root| !profile.starts_with(root) && !root.starts_with(&profile))
    );
}
