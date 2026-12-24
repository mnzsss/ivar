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
