//! Inventories saved with `--save`: diff, export and forget.

use super::*;

/// Save the hall's inventory, without the developer's home, under `name`.
fn save(root: &Utf8Path, name: &str, model: &str) {
    let input = InspectInput {
        save: Some(name.to_owned()),
        model: Some(model.to_owned()),
        hall_only: true,
        ..InspectInput::default()
    };
    inspect(&Ctx::new(root.to_owned()), &input).unwrap();
}

fn compare(root: &Utf8Path, before: &str, after: &str) -> diff::DiffReport {
    let input = DiffInput {
        before: before.to_owned(),
        after: after.to_owned(),
    };
    diff::run(&Ctx::new(root.to_owned()), &input).unwrap().value
}

#[test]
fn a_diff_lists_additions_removals_and_changes_with_method_and_scope() {
    let (_g, root) = seeded_hall();
    write(&root.join("HALL.md"), "Hall notes.\n");
    write(&root.join(".claude/settings.json"), "{}\n");
    save(&root, "before", "claude");
    write(&root.join("HALL.md"), "Hall notes, and more of them.\n");
    std::fs::remove_file(root.join(".claude/settings.json")).unwrap();
    write(
        &root.join(".ivar/skills/s/SKILL.md"),
        "---\nname: s\n---\nBody\n",
    );
    save(&root, "after", "claude");

    let report = compare(&root, "before", "after");

    assert!(report.added.iter().any(|r| r.id.contains("skills/s")));
    assert!(
        report
            .removed
            .iter()
            .any(|r| r.id.contains("settings.json"))
    );
    let hall = report
        .changed
        .iter()
        .find(|c| c.after.id.contains("HALL.md"))
        .unwrap();
    assert!(hall.after.bytes > hall.before.bytes);
    assert_eq!(hall.tokens, "comparable");
    assert_eq!(hall.after.scope, "hall");
    assert!(hall.after.method.starts_with("estimate:"));
    assert_eq!(hall.after.hash.len(), 12);
}

#[test]
fn tokens_of_different_methods_are_incomparable_until_the_content_was_counted() {
    let (_g, root) = seeded_hall();
    write(&root.join("HALL.md"), "Hall notes.\n");
    save(&root, "claude", "claude");
    write(&root.join("HALL.md"), "Other notes.\n");
    save(&root, "gpt", "gpt-4o");

    let first = compare(&root, "claude", "gpt");
    assert!(first.changed.iter().any(|c| c.tokens == "incomparable"));

    write(&root.join("HALL.md"), "Hall notes.\n");
    save(&root, "gpt-same", "gpt-4o");
    let second = compare(&root, "claude", "gpt");

    let hall = second
        .changed
        .iter()
        .find(|c| c.after.id.contains("HALL.md"))
        .unwrap();
    assert_eq!(hall.tokens, "comparable");
    assert_eq!(hall.before.method, hall.after.method);
}

#[test]
fn snapshots_store_no_content_or_secret() {
    let (_g, root) = seeded_hall();
    write(&root.join("HALL.md"), "PRIVATE-HALL-SENTENCE\n");
    write(
        &root.join(".mcp.json"),
        r#"{"mcpServers":{"x":{"env":{"TOKEN":"SECRET-TOKEN-VALUE"}}}}"#,
    );
    write(
        &root.join(".ivar/skills/s/SKILL.md"),
        "---\nname: s\n---\nPRIVATE-SKILL-BODY\n",
    );

    save(&root, "one", "claude");

    let mut stored = Vec::new();
    for suffix in ["memory.db", "memory.db-wal"] {
        stored.extend(std::fs::read(root.join(".ivar").join(suffix)).unwrap_or_default());
    }
    let stored = String::from_utf8_lossy(&stored);
    for secret in [
        "PRIVATE-HALL-SENTENCE",
        "SECRET-TOKEN-VALUE",
        "PRIVATE-SKILL-BODY",
    ] {
        assert!(!stored.contains(secret), "{secret}");
    }
    assert!(!stored.contains(root.as_str()), "no absolute path");
}

#[test]
fn an_export_holds_no_content_or_absolute_path_unless_full_which_warns() {
    let (_g, outer) = hall_root();
    let (_s, seeded) = seeded_hall();
    let root = outer.join("hall");
    std::fs::rename(&seeded, &root).unwrap();
    write(&outer.join("CLAUDE.md"), "PARENT-RULES\n");
    write(&root.join("HALL.md"), "HALL-SENTENCE\n");
    let run = |full| {
        let input = InspectInput {
            full,
            hall_only: true,
            ..InspectInput::default()
        };
        inspect(&Ctx::new(root.clone()), &input).unwrap()
    };

    let safe = run(false);
    let json = serde_json::to_string(&safe.value).unwrap();
    assert!(safe.warnings.is_empty());
    assert!(!json.contains(outer.as_str()), "{json}");
    assert!(!json.contains("HALL-SENTENCE") && !json.contains("PARENT-RULES"));
    assert!(safe.value.sources.iter().all(|s| s.version.len() == 12));
    assert!(
        safe.value
            .sources
            .iter()
            .any(|s| s.origin == "../CLAUDE.md")
    );

    let full = run(true);
    assert_eq!(full.warnings[0].code, "context.full_export");
    assert!(
        serde_json::to_string(&full.value)
            .unwrap()
            .contains(outer.as_str())
    );
}

#[test]
fn a_session_start_snapshot_is_kept_under_the_session_id() {
    let (_g, root) = seeded_hall();
    write(&root.join("HALL.md"), "Hall.\n");

    assert!(
        crate::action::context::snapshot::on_session_start(
            &root,
            "session-1",
            crate::domain::provider::Provider::ClaudeCode,
            "x"
        )
        .is_none()
    );
    assert!(
        crate::action::context::snapshot::on_session_start(
            &root,
            "session-2",
            crate::domain::provider::Provider::ClaudeCode,
            "x"
        )
        .is_none()
    );

    assert!(compare(&root, "session-1", "session-2").changed.is_empty());
}

#[test]
fn forget_deletes_what_was_stored_and_refuses_an_unknown_name() {
    let (_g, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());
    save(&root, "one", "claude");
    save(&root, "two", "claude");
    let run = |snapshot: Option<&str>, telemetry| {
        forget::run(
            &ctx,
            &ForgetInput {
                snapshot: snapshot.map(str::to_owned),
                telemetry,
                captures: false,
            },
        )
    };

    assert_eq!(run(None, true).unwrap().value.snapshots, 0);
    assert_eq!(run(Some("one"), false).unwrap().value.snapshots, 1);
    assert_eq!(
        run(Some("one"), false).unwrap_err().code,
        "context.unknown_snapshot"
    );
    assert_eq!(run(None, false).unwrap().value.snapshots, 1);
}

#[test]
fn unsupported_sessions_return_an_alternative_before_measuring() {
    use crate::action::context::report::{self, ReportInput};
    use crate::domain::name::SessionId;
    use crate::domain::provider::Provider;
    use crate::domain::session::{SessionState, rfc3339_now};

    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    for provider in [Provider::OpenCode, Provider::Omp] {
        let id = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap();
        let view = layout.discovery_session(&id);
        std::fs::create_dir_all(&view).unwrap();
        SessionState::new(provider, rfc3339_now())
            .write(&view)
            .unwrap();
        let ctx = Ctx::new(view);
        let inspect = inspect(&ctx, &InspectInput::default()).unwrap_err();
        let report = report::run(&ctx, &ReportInput::default()).unwrap_err();
        for error in [inspect, report] {
            assert_eq!(error.code, "context.unsupported");
            assert!(error.what.contains(provider.id()));
            assert!(error.what.contains("Claude Code or Codex"));
        }
    }
}

#[test]
fn outside_a_session_an_unsupported_default_provider_does_not_block_the_inventory() {
    use crate::domain::name::HallName;
    use crate::domain::provider::Provider;
    use crate::store::manifest::{Manifest, Providers};

    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let write = |available: Vec<Provider>| {
        let name = HallName::new("acme").unwrap();
        let providers = Providers::new(available, Provider::OpenCode);
        let manifest = Manifest::new(name, providers, vec![]).unwrap();
        Manifest::write(&layout, &manifest).unwrap();
    };
    let ctx = Ctx::new(root);

    write(vec![Provider::OpenCode, Provider::ClaudeCode]);
    let report = inspect(&ctx, &InspectInput::default()).unwrap().value;
    let providers: Vec<_> = report.capabilities.iter().map(|c| c.provider).collect();
    assert_eq!(providers, [Provider::OpenCode, Provider::ClaudeCode]);

    write(vec![Provider::OpenCode]);
    let error = inspect(&ctx, &InspectInput::default()).unwrap_err();
    assert_eq!(error.code, "context.unsupported");
}
