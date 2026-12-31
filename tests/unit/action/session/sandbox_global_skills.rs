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
fn a_skill_free_profile_allows_global_mutations_under_landlock() {
    use serde_json::json;

    let (_guard, home) = canonical_temp_dir();
    let ctx = crate::action::Ctx::new(home.clone()).with_home(Some(home.clone()));
    let layout = crate::store::layout::GlobalLayout::at(&home);
    let profile = layout.root().join("profile");
    let config = crate::domain::global::GlobalConfig::new(
        BTreeSet::from([Provider::ClaudeCode, Provider::Codex]),
        BTreeSet::new(),
    );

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

    fs::write_text(
        &layout.root().join("config.json"),
        &serde_json::to_string(&config).unwrap(),
    )
    .unwrap();

    assert!(crate::store::harness_profile::state::restricted(&layout));
    let mut roots = Vec::new();
    for dir in folders_to_write(&ctx).unwrap() {
        split_around_profile(&dir, &profile, &mut roots);
    }
    assert!(roots.contains(&layout.repo()));
    assert!(roots.contains(&layout.staging()));
    assert!(roots.contains(&layout.settings()));
    assert!(roots.contains(&home.join(".claude/skills")));
    assert!(roots.contains(&home.join(".agents/skills")));
    assert!(
        roots
            .iter()
            .all(|root| !profile.starts_with(root) && !root.starts_with(&profile))
    );
    let confined = landlock_available();
    roots.push(Utf8PathBuf::from("/dev/null"));
    let sandbox = Sandbox::from_roots(roots);
    std::thread::spawn(move || {
        if confined {
            assert!(!matches!(
                sandbox.apply().unwrap(),
                SandboxStatus::Unavailable { .. }
            ));
        }
        // The second create recovers staging left by the first one.
        for id in ["notes", "review"] {
            crate::action::global::create(
                &ctx,
                &CreateInput {
                    id: id.to_owned(),
                    description: "Take notes".to_owned(),
                    hall: false,
                },
            )
            .unwrap();
        }
        crate::action::global::disable(
            &ctx,
            &crate::action::skill::toggle::ToggleInput {
                skill: "review".to_owned(),
            },
        )
        .unwrap();
        if confined {
            assert!(std::fs::write(profile.join("active.json"), "blocked").is_err());
        }
    })
    .join()
    .unwrap();

    assert!(home.join(".claude/skills/notes/SKILL.md").exists());
    assert!(home.join(".agents/skills/notes/SKILL.md").exists());
    assert!(layout.skill("review").join("SKILL.md").exists());
    assert!(!home.join(".claude/skills/review").exists());
    assert!(layout.config().is_file());
    let updated = crate::store::global::read_config(&layout).unwrap().unwrap();
    assert_eq!(updated.providers, config.providers);
    assert_eq!(updated.disabled, BTreeSet::from(["review".to_owned()]));
}
