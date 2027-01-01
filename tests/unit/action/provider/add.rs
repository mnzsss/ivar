#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::error::Status;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::test_support::{hall_root, seeded_hall};

fn add_input(name: &str) -> AddInput {
    AddInput {
        name: name.to_owned(),
    }
}

/// The providers recorded in ivar.json, read back off disk.
fn persisted_available(root: &Utf8PathBuf) -> Vec<Provider> {
    let layout = Layout::at(root.clone());
    Manifest::read(&layout)
        .unwrap()
        .unwrap()
        .providers()
        .available()
        .to_vec()
}

#[test]
fn add_registers_a_provider_and_keeps_the_default() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());

    let report = add(&ctx, &add_input("opencode")).unwrap();

    assert!(report.is_clean());
    assert_eq!(report.value.provider, Provider::OpenCode);
    assert_eq!(
        report.value.available,
        vec![Provider::ClaudeCode, Provider::OpenCode]
    );
    assert_eq!(report.value.default, Provider::ClaudeCode);
    assert_eq!(
        persisted_available(&root),
        vec![Provider::ClaudeCode, Provider::OpenCode],
        "ivar.json must record the new provider"
    );
}

#[test]
fn provider_add_materialises_the_new_providers_commands() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());

    let report = add(&ctx, &add_input("opencode")).unwrap();

    assert!(report.is_clean());
    for command in crate::harness::commands::catalog() {
        assert!(
            std::path::Path::new(&root)
                .join(".opencode/commands")
                .join(command.file_name())
                .is_file(),
            "{} should be materialised immediately, without a follow-up sync",
            command.file_name()
        );
    }
}

#[test]
fn provider_add_creates_the_new_aliases_through_the_shared_reconciler() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());

    let report = add(&ctx, &add_input("opencode")).unwrap();

    assert!(report.is_clean());
    assert!(
        crate::domain::context::root_file::is_generated(
            &fs::read_text(&root.join("AGENTS.md")).unwrap().unwrap()
        ),
        "adding OpenCode must immediately create its generated root alias"
    );
    // The existing Claude alias is untouched.
    assert!(crate::domain::context::root_file::is_generated(
        &fs::read_text(&root.join("CLAUDE.md")).unwrap().unwrap()
    ));
}

#[test]
fn adding_a_provider_links_no_hall_skill_at_the_root() {
    let (_guard, root) = seeded_hall();
    let dir = Layout::at(root.clone()).hall_skills().join("audit");
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        "---\nname: audit\ndescription: audit skill\n---\n\nBody.\n",
    )
    .unwrap();

    let report = add(&Ctx::new(root.clone()), &add_input("omp")).unwrap();
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(report.value.skill_targets, 0);
    assert!(!root.join(".omp/skills/audit").exists());
    assert!(!root.join(".claude/skills/audit").exists());
}

#[test]
fn provider_add_conflict_warns_and_keeps_the_provider_persisted() {
    let (_guard, root) = seeded_hall();
    // An occupied AGENTS.md the reconciler must preserve byte for byte.
    fs::write_text(&root.join("AGENTS.md"), "legacy, precious\n").unwrap();
    let ctx = Ctx::new(root.clone());

    let report = add(&ctx, &add_input("opencode")).unwrap();

    assert!(!report.is_clean(), "a conflict must not be a clean run");
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == "instructions.adoption_required"),
        "warnings: {:?}",
        report.warnings
    );
    assert_eq!(
        fs::read_text(&root.join("AGENTS.md")).unwrap().unwrap(),
        "legacy, precious\n"
    );
    assert_eq!(
        persisted_available(&root),
        vec![Provider::ClaudeCode, Provider::OpenCode],
        "the provider must stay registered even when its alias conflicted"
    );
}

#[test]
fn provider_add_returns_warning_when_commands_cannot_be_written() {
    let (_guard, root) = seeded_hall();
    // Occupy OpenCode's command-directory parent with a regular file, so
    // `ensure_dir` cannot create `.opencode/commands` under it.
    fs::write_text(&root.join(".opencode"), "not a directory\n").unwrap();
    let ctx = Ctx::new(root.clone());

    let report = add(&ctx, &add_input("opencode")).unwrap();

    assert!(
        !report.is_clean(),
        "a failed command write must not be clean"
    );
    assert_eq!(
        report.warnings[0].code,
        "provider.commands_not_materialised"
    );
    assert_eq!(report.warnings[0].subject, "opencode");
    assert!(report.warnings[0].what.contains("ivar sync"));
    assert_eq!(
        persisted_available(&root),
        vec![Provider::ClaudeCode, Provider::OpenCode],
        "the provider must stay registered even when its commands could not be written"
    );
}

#[test]
fn add_refuses_an_unknown_provider() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());

    let failure = add(&ctx, &add_input("bogus")).unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
    assert_eq!(failure.code, "provider.unknown_id");
    assert!(
        failure.what.contains("claude-code") && failure.what.contains("opencode"),
        "the refusal must name the valid ids: {}",
        failure.what
    );
    assert_eq!(
        persisted_available(&root),
        vec![Provider::ClaudeCode],
        "an unknown provider must not touch ivar.json"
    );
}

#[test]
fn add_does_not_duplicate_an_existing_provider() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());
    add(&ctx, &add_input("opencode")).unwrap();

    let failure = add(&ctx, &add_input("opencode")).unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
    assert_eq!(failure.code, "provider.already_available");
    assert_eq!(
        persisted_available(&root),
        vec![Provider::ClaudeCode, Provider::OpenCode],
        "a duplicate add must not change ivar.json"
    );
}

#[test]
fn add_outside_a_hall_is_blocked() {
    let (_guard, root) = hall_root();
    let ctx = Ctx::new(root);

    let failure = add(&ctx, &add_input("opencode")).unwrap_err();

    assert_eq!(failure.code, "hall.not_found");
}

#[test]
fn the_human_surface_names_the_registered_provider() {
    let outcome = AddOutcome {
        root: Utf8PathBuf::from("/hall"),
        provider: Provider::OpenCode,
        available: vec![Provider::ClaudeCode, Provider::OpenCode],
        default: Provider::ClaudeCode,
        skill_targets: 0,
    };

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();

    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Registered provider `opencode` in /hall — available: claude-code, opencode \
             (default: claude-code).\n"
    );
}

#[test]
fn the_human_surface_appends_skill_targets_when_positive() {
    let outcome = AddOutcome {
        root: Utf8PathBuf::from("/hall"),
        provider: Provider::OpenCode,
        available: vec![Provider::ClaudeCode, Provider::OpenCode],
        default: Provider::ClaudeCode,
        skill_targets: 1,
    };

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();

    assert_eq!(
        String::from_utf8(out).unwrap(),
        "Registered provider `opencode` in /hall — available: claude-code, opencode \
             (default: claude-code). Skill targets changed: 1.\n"
    );
}

#[test]
fn add_reports_the_root_links_it_removes_when_a_hall_skill_was_linked_there() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());
    let dir = Layout::at(root.clone()).hall_skills().join("audit");
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        "---\nname: audit\ndescription: audit skill\n---\n\nBody.\n",
    )
    .unwrap();
    crate::test_support::legacy_root_link(
        &root,
        "audit",
        crate::domain::skill_sync::TargetId::Claude,
    );

    let report = add(&ctx, &add_input("opencode")).unwrap();

    assert_eq!(report.value.skill_targets, 1);
    assert!(!root.join(".claude/skills/audit").exists());
}

#[test]
fn add_t3_requires_claude_code_to_be_listed() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());
    add(&ctx, &add_input("opencode")).unwrap();
    crate::action::provider::remove::remove(
        &ctx,
        &crate::action::provider::remove::RemoveInput {
            name: "claude-code".to_owned(),
            default: Some("opencode".to_owned()),
        },
    )
    .unwrap();
    let failure = add(&ctx, &add_input("t3")).unwrap_err();
    assert_eq!(failure.code, "manifest.hosted_provider_needs_host");
    assert_eq!(persisted_available(&root), vec![Provider::OpenCode]);
}

#[test]
fn add_keeps_the_root_link_of_a_hall_skill_named_ivar() {
    let (_guard, root) = seeded_hall();
    let manifest = Layout::at(root.clone()).manifest();
    let mut raw: serde_json::Value =
        serde_json::from_str(&fs::read_text(&manifest).unwrap().unwrap()).unwrap();
    raw["skills"] = serde_json::json!({ "expose_at_root": true });
    fs::write_text(&manifest, &raw.to_string()).unwrap();
    let dir = Layout::at(root.clone()).hall_skills().join("ivar-foo");
    fs::ensure_dir(&dir).unwrap();
    fs::write_text(
        &dir.join("SKILL.md"),
        "---\nname: ivar-foo\ndescription: d\n---\n\nBody.\n",
    )
    .unwrap();

    add(&Ctx::new(root.clone()), &add_input("codex")).unwrap();

    assert!(root.join(".agents/skills/ivar-foo/SKILL.md").exists());
}
