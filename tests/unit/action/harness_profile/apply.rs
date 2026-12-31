#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn compensates_successful_writes_in_reverse_order_after_failure() {
    let changes: Vec<_> = ["a", "b", "c"]
        .into_iter()
        .map(|p| PlannedTarget {
            path: Utf8PathBuf::from(p),
            before: TargetValue::Missing,
            after: TargetValue::File(p.as_bytes().to_vec()),
            executable: false,
        })
        .collect();
    let mut seen = Vec::new();
    let failure = apply_change_set(&changes, |path, value| {
        seen.push((
            path.as_str().to_owned(),
            matches!(value, TargetValue::Missing),
        ));
        if path.as_str() == "c" {
            Err(std::io::Error::other("injected"))
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert_eq!(
        seen,
        vec![
            ("a".into(), false),
            ("b".into(), false),
            ("c".into(), false),
            ("b".into(), true),
            ("a".into(), true)
        ]
    );
    assert!(failure.unrestored.is_empty());
}

#[test]
fn recovery_after_rename_before_progress_preserves_external_edit() {
    let before = TargetValue::File(b"before".to_vec());
    let after = TargetValue::File(b"after".to_vec());
    let local = TargetValue::File(b"local edit".to_vec());
    assert_eq!(
        recover_target(&before, &before, &after),
        RecoveryAction::Keep
    );
    assert_eq!(
        recover_target(&after, &before, &after),
        RecoveryAction::Restore
    );
    assert_eq!(
        recover_target(&local, &before, &after),
        RecoveryAction::Conflict
    );
}

type Test = Result<(), Box<dyn std::error::Error>>;

#[test]
fn prepared_activation_recovery_uses_native_values_and_commit_pointer() -> Test {
    let temp = tempfile::tempdir()?;
    let home = Utf8PathBuf::try_from(temp.path().canonicalize()?)?;
    let layout = GlobalLayout::at(&home);
    let ctx = Ctx::new(home.clone()).with_home(Some(home.clone()));
    let targets = [
        (receipt::Provider::Claude, ".claude/settings.json"),
        (receipt::Provider::Codex, ".codex/config.toml"),
    ];
    let mut plan = ProfilePlan {
        operation: ProfileOperation::Apply,
        repo_identity: format!("origin-sha256:{}", "1".repeat(64)),
        active_receipt_id: None,
        managed_elements: Vec::new(),
        revision: "2".repeat(40),
        fingerprint: String::new(),
        changes: Vec::new(),
        conflicts: Vec::new(),
        unsupported: Vec::new(),
        restores: BTreeSet::new(),
    };
    for (provider, path) in targets {
        let path = home.join(path);
        let after = TargetValue::File(provider.as_str().as_bytes().to_vec());
        let before = TargetValue::Missing;
        plan.changes.push(PlannedTarget {
            path: path.clone(),
            before: before.clone(),
            after: after.clone(),
            executable: false,
        });
        plan.managed_elements.push(super::super::ManagedElement {
            provider,
            kind: receipt::Kind::Model,
            skill_id: None,
            path,
            before,
            after,
        });
    }
    let receipt_id = new_id();
    let id = new_id();
    let journal = prepare_journal(&layout, &plan, id.clone(), None, receipt_id.clone())?;
    save_receipt(&layout, &plan, &receipt_id)?;
    persist_json(&layout, "profile/journal/current.json", &journal)?;
    let bytes = fs::read(state::journal_path(&layout))?;
    let [first, second] = plan.changes.as_slice() else {
        return Err("fixture requires two targets".into());
    };
    replace(&first.path, &first.before, &first.after, false)?;
    let local = TargetValue::File(b"external edit".to_vec());
    replace(&second.path, &second.before, &local, false)?;
    for operation in [ProfileOperation::Apply, ProfileOperation::Rollback] {
        let result = apply(&ctx, "unused", operation);
        assert!(matches!(result, Err(failure) if failure.code == "profile.recovery_pending"));
        assert_eq!(read_value(&first.path)?, first.after);
        assert_eq!(read_value(&second.path)?, local);
        assert_eq!(receipt::read_active(&layout)?, None);
        assert_eq!(fs::read(state::journal_path(&layout))?, bytes);
    }
    let failed = super::super::recover(&ctx);
    assert!(matches!(failed, Err(failure) if failure.code == "profile.recovery_conflict"));
    assert_eq!(read_value(&first.path)?, first.before);
    assert_eq!(read_value(&second.path)?, local);
    assert_eq!(fs::read(state::journal_path(&layout))?, bytes);

    replace(&second.path, &local, &second.before, false)?;
    assert!(matches!(
        recover_activation(&ctx, &layout, &bytes)?,
        ActivationRecovery::Reverted
    ));
    assert!(!state::journal_pending(&layout));
    assert_eq!(receipt::read_active(&layout)?, None);

    let id = new_id();
    let journal = prepare_journal(&layout, &plan, id.clone(), None, receipt_id.clone())?;
    persist_json(&layout, "profile/journal/current.json", &journal)?;
    for change in &plan.changes {
        replace(&change.path, &change.before, &change.after, false)?;
    }
    let pointer = receipt::Pointer {
        schema: 1,
        transaction_id: id,
        active: Some(active_for(&receipt::read_receipt(&layout, &receipt_id)?)),
    };
    persist_json(&layout, "profile/active.json", &pointer)?;
    let bytes = fs::read(state::journal_path(&layout))?;
    assert!(matches!(
        recover_activation(&ctx, &layout, &bytes)?,
        ActivationRecovery::Committed
    ));
    assert!(!state::journal_pending(&layout));
    assert_eq!(receipt::read_active(&layout)?.as_ref(), Some(&pointer));
    for change in &plan.changes {
        assert_eq!(read_value(&change.path)?, change.after);
    }
    recover_partial_rollback(&ctx, &layout, &plan, pointer, receipt_id)
}

fn recover_partial_rollback(
    ctx: &Ctx,
    layout: &GlobalLayout,
    plan: &ProfilePlan,
    pointer: receipt::Pointer,
    receipt_id: String,
) -> Test {
    // One destination is already restored when rollback is planned.
    let [restored, pending] = plan.changes.as_slice() else {
        return Err("fixture requires two targets".into());
    };
    replace(&restored.path, &restored.after, &restored.before, false)?;
    let mut rollback = plan.clone();
    rollback.operation = ProfileOperation::Rollback;
    rollback.changes = vec![PlannedTarget {
        path: pending.path.clone(),
        before: pending.after.clone(),
        after: pending.before.clone(),
        executable: false,
    }];
    let rollback_id = new_id();
    let journal = prepare_journal(
        layout,
        &rollback,
        rollback_id.clone(),
        Some(pointer.clone()),
        receipt_id,
    )?;
    persist_json(layout, "profile/journal/current.json", &journal)?;
    let bytes = fs::read(state::journal_path(layout))?;
    write_native(layout, &rollback_id, &rollback)?;
    assert!(matches!(
        recover_activation(ctx, layout, &bytes)?,
        ActivationRecovery::Reverted
    ));
    assert!(!state::journal_pending(layout));
    assert_eq!(receipt::read_active(layout)?, Some(pointer));
    assert_eq!(read_value(&restored.path)?, restored.before);
    assert_eq!(read_value(&pending.path)?, pending.after);

    Ok(())
}

/// Refuses, and keeps what the person would have read before answering.
#[derive(Debug, Default)]
struct Refusing(std::sync::Mutex<String>);

impl crate::action::confirm::Confirm for Refusing {
    fn confirm(&self, _: &str, caveat: Option<&str>) -> Result<bool, Failure> {
        if let Ok(mut shown) = self.0.lock() {
            *shown = caveat.unwrap_or_default().to_owned();
        }
        Ok(false)
    }

    fn select_many(
        &self,
        _: &str,
        _: &[crate::action::confirm::SelectOption],
    ) -> Result<Vec<usize>, Failure> {
        Ok(Vec::new())
    }

    fn select_one(
        &self,
        _: &str,
        _: &[crate::action::confirm::SelectOption],
    ) -> Result<Option<usize>, Failure> {
        Ok(None)
    }
}

#[test]
fn a_skill_without_an_executable_file_still_asks_and_shows_every_file() -> Test {
    let temp = tempfile::tempdir()?;
    let home = Utf8PathBuf::try_from(temp.path().canonicalize()?)?;
    let layout = GlobalLayout::at(&home);
    let refusing = std::sync::Arc::new(Refusing::default());
    let ctx = Ctx::new(home.clone())
        .with_home(Some(home.clone()))
        .with_confirm(refusing.clone());
    let repo = git2::Repository::init(layout.repo())?;
    repo.remote("origin", "personal.git")?;
    let mut index = repo.index()?;
    let header = b"---\nname: demo\ndescription: Runs `python3 run.py`\n---\n";
    let script = b"print('hello')\n";
    for (path, bytes) in [
        (
            "profile/manifest.json",
            br#"{"version":1,"skills":["demo"]}"#.as_slice(),
        ),
        ("skills/demo/SKILL.md", header.as_slice()),
        ("skills/demo/run.py", script.as_slice()),
    ] {
        let path = layout.repo().join(path);
        create_parents(path.parent().ok_or("missing parent")?, false)?;
        write_file(&path, bytes, 0o600)?;
        index.add_path(path.strip_prefix(layout.repo())?.as_std_path())?;
    }
    let tree = repo.find_tree(index.write_tree()?)?;
    let signature = git2::Signature::now("Ivar fixture", "fixture@example.org")?;
    let oid = repo.commit(Some("HEAD"), &signature, &signature, "profile", &tree, &[])?;
    let plan = preview::preview_revision(&ctx, "HEAD")?.value;
    state::write_preview(
        &layout,
        &state::PreviewRecord {
            schema: 1,
            fingerprint: plan.fingerprint.clone(),
            operation: state::Operation::Apply,
            request: state::PreviewRequest {
                revision: Some(oid.to_string()),
            },
        },
    )?;

    let refused = apply(&ctx, &plan.fingerprint, ProfileOperation::Apply);

    assert!(matches!(refused, Err(failure) if failure.code == "profile.approval_required"));
    assert_eq!(
        read_value(&home.join(".claude/skills/demo"))?,
        TargetValue::Missing
    );
    let shown = refusing.0.lock().map_err(|_| "poisoned")?;
    for (name, bytes) in [("SKILL.md", header.as_slice()), ("run.py", script)] {
        assert!(shown.contains(name), "{shown}");
        assert!(shown.contains(&hash::bytes(bytes)), "{shown}");
    }
    Ok(())
}

#[test]
fn approved_projection_preserves_an_independent_handler_and_typed_skill_assets() -> Test {
    use std::sync::Arc;

    let temp = tempfile::tempdir()?;
    let home = Utf8PathBuf::try_from(temp.path().canonicalize()?)?;
    let layout = GlobalLayout::at(&home);
    let ctx = Ctx::new(home.clone())
        .with_home(Some(home.clone()))
        .with_confirm(Arc::new(crate::action::confirm::FixedInteractive {
            answer: true,
        }));
    let repo = git2::Repository::init(layout.repo())?;
    repo.remote("origin", "personal.git")?;
    let mut index = repo.index()?;
    let manifest = br#"{"version":1,"session_start":["claude"],"skills":["demo"]}"#;
    let script = b"#!/bin/sh\nprintf 'hello\\n'\n";
    for (path, bytes, mode) in [
        ("profile/manifest.json", manifest.as_slice(), 0o600),
        (
            "profile/hooks/claude-session-start.sh",
            script.as_slice(),
            0o600,
        ),
        (
            "skills/demo/SKILL.md",
            b"---\nname: demo\ndescription: Test skill\n---\n".as_slice(),
            0o600,
        ),
        ("skills/demo/run.sh", script.as_slice(), 0o700),
    ] {
        let path = layout.repo().join(path);
        create_parents(path.parent().ok_or("missing parent")?, false)?;
        write_file(&path, bytes, mode)?;
        index.add_path(path.strip_prefix(layout.repo())?.as_std_path())?;
    }
    let link = layout.repo().join("skills/demo/alias");
    symlink(Utf8Path::new("run.sh"), &link)?;
    index.add_path(Utf8Path::new("skills/demo/alias").as_std_path())?;
    let tree = repo.find_tree(index.write_tree()?)?;
    let signature = git2::Signature::now("Ivar fixture", "fixture@example.org")?;
    let oid = repo.commit(Some("HEAD"), &signature, &signature, "profile", &tree, &[])?;
    let settings = home.join(".claude/settings.json");
    create_parents(settings.parent().ok_or("settings parent")?, false)?;
    let native = serde_json::json!({"hooks": {"SessionStart": [
        {"matcher":"startup", "hooks":[{"type":"command","command":"echo independent"}]}
    ]}});
    fs::write(&settings, serde_json::to_vec(&native)?)?;
    let plan = preview::preview_revision(&ctx, "HEAD")?.value;
    let interrupted_receipt = new_id();
    let interrupted = prepare_journal(&layout, &plan, new_id(), None, interrupted_receipt.clone())?;
    save_receipt(&layout, &plan, &interrupted_receipt)?;
    persist_json(&layout, "profile/journal/current.json", &interrupted)?;
    let first = plan.changes.first().ok_or("planned native change")?;
    replace(&first.path, &first.before, &first.after, false)?;
    super::super::recover(&ctx)?;
    let plan = preview::preview_revision(&ctx, "HEAD")?.value;
    state::write_preview(
        &layout,
        &state::PreviewRecord {
            schema: 1,
            fingerprint: plan.fingerprint.clone(),
            operation: state::Operation::Apply,
            request: state::PreviewRequest {
                revision: Some(oid.to_string()),
            },
        },
    )?;
    apply(&ctx, &plan.fingerprint, ProfileOperation::Apply)?;
    let active: serde_json::Value = serde_json::from_slice(&fs::read(&settings)?)?;
    let hooks = active
        .pointer("/hooks/SessionStart")
        .and_then(serde_json::Value::as_array)
        .ok_or("installed hooks")?;
    assert_eq!(hooks.len(), 2);
    assert_eq!(hooks.first(), native.pointer("/hooks/SessionStart/0"));
    let snapshot = state::snapshots(&layout)
        .join(oid.to_string())
        .join("profile/hooks/claude-session-start.sh");
    assert_eq!(fs::read(snapshot)?, script);
    let skill = state::snapshots(&layout)
        .join(oid.to_string())
        .join("skills/demo");
    assert_eq!(fs::read(skill.join("run.sh"))?, script);
    assert_eq!(native_mode(&skill.join("run.sh")) & 0o100, 0o100);
    assert_eq!(skill.join("alias").read_link_utf8()?, "run.sh");
    assert_eq!(home.join(".agents/skills/demo").read_link_utf8()?, skill);

    let plan = preview::preview_rollback(&ctx)?.value;
    state::write_preview(
        &layout,
        &state::PreviewRecord {
            schema: 1,
            fingerprint: plan.fingerprint.clone(),
            operation: state::Operation::Rollback,
            request: state::PreviewRequest { revision: None },
        },
    )?;
    apply(&ctx, &plan.fingerprint, ProfileOperation::Rollback)?;
    let restored: serde_json::Value = serde_json::from_slice(&fs::read(settings)?)?;
    assert_eq!(restored, native);
    Ok(())
}

/// A linked clone whose only commit selects the plain skill `demo`.
struct Enrolled {
    _temp: tempfile::TempDir,
    home: Utf8PathBuf,
    layout: GlobalLayout,
    ctx: Ctx,
    repo: git2::Repository,
}

impl Enrolled {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let home = Utf8PathBuf::try_from(temp.path().canonicalize()?)?;
        let layout = GlobalLayout::at(&home);
        let ctx = Ctx::new(home.clone())
            .with_home(Some(home.clone()))
            .with_confirm(std::sync::Arc::new(
                crate::action::confirm::FixedInteractive { answer: true },
            ));
        let repo = git2::Repository::init(layout.repo())?;
        repo.remote("origin", "personal.git")?;
        let enrolled = Self {
            _temp: temp,
            home,
            layout,
            ctx,
            repo,
        };
        for (path, bytes) in [
            (
                "profile/manifest.json",
                r#"{"version":1,"skills":["demo"]}"#,
            ),
            (
                "skills/demo/SKILL.md",
                "---\nname: demo\ndescription: Test skill\n---\n",
            ),
        ] {
            let path = enrolled.layout.repo().join(path);
            fs::create_dir_all(path.parent().ok_or("parent")?)?;
            fs::write(path, bytes)?;
        }
        enrolled.commit()?;
        Ok(enrolled)
    }

    /// Commit the clone as it is.
    fn commit(&self) -> Test {
        let mut index = self.repo.index()?;
        index.add_all(["*"], git2::IndexAddOption::DEFAULT, None)?;
        index.update_all(["*"], None)?;
        index.write()?;
        let tree = self.repo.find_tree(index.write_tree()?)?;
        let sign = git2::Signature::now("Ivar fixture", "fixture@example.org")?;
        let parent = self
            .repo
            .head()
            .ok()
            .map(|head| head.peel_to_commit())
            .transpose()?;
        let parents: Vec<_> = parent.iter().collect();
        self.repo
            .commit(Some("HEAD"), &sign, &sign, "fixture", &tree, &parents)?;
        Ok(())
    }

    fn run(&self, operation: ProfileOperation) -> Test {
        let (plan, recorded) = match operation {
            ProfileOperation::Apply => (
                preview::preview_revision(&self.ctx, "HEAD")?.value,
                state::Operation::Apply,
            ),
            ProfileOperation::Rollback => (
                preview::preview_rollback(&self.ctx)?.value,
                state::Operation::Rollback,
            ),
        };
        state::write_preview(
            &self.layout,
            &state::PreviewRecord {
                schema: 1,
                fingerprint: plan.fingerprint.clone(),
                operation: recorded,
                request: state::PreviewRequest {
                    revision: (operation == ProfileOperation::Apply).then(|| plan.revision.clone()),
                },
            },
        )?;
        apply(&self.ctx, &plan.fingerprint, operation)?;
        Ok(())
    }

    /// Link the skill as `ivar skill sync -g` does.
    fn link_skill(&self) -> Result<Utf8PathBuf, Box<dyn std::error::Error>> {
        let entry = self.home.join(".claude/skills/demo");
        fs::create_dir_all(entry.parent().ok_or("parent")?)?;
        symlink(&self.layout.skill("demo"), &entry)?;
        Ok(entry)
    }
}

#[test]
fn rollback_restores_the_link_of_a_skill_that_left_the_clone() -> Test {
    let enrolled = Enrolled::new()?;
    let entry = enrolled.link_skill()?;
    let before = read_value(&entry)?;
    enrolled.run(ProfileOperation::Apply)?;
    assert_ne!(read_value(&entry)?, before);
    fs::remove_dir_all(enrolled.layout.repo().join("skills"))?;
    enrolled.commit()?;

    enrolled.run(ProfileOperation::Rollback)?;
    assert_eq!(read_value(&entry)?, before);
    assert!(
        receipt::read_active(&enrolled.layout)?.is_some_and(|pointer| pointer.active.is_none())
    );
    Ok(())
}

#[test]
fn rollback_restores_a_skill_of_a_clone_kept_behind_a_link() -> Test {
    let enrolled = Enrolled::new()?;
    let clone = enrolled.home.join("dotfiles");
    fs::rename(enrolled.layout.repo(), &clone)?;
    symlink(&clone, &enrolled.layout.repo())?;
    let entry = enrolled.link_skill()?;
    let before = read_value(&entry)?;
    enrolled.run(ProfileOperation::Apply)?;
    enrolled.run(ProfileOperation::Rollback)?;
    assert_eq!(read_value(&entry)?, before);
    Ok(())
}

#[test]
fn rollback_names_a_skill_it_cannot_review() -> Test {
    let enrolled = Enrolled::new()?;
    let entry = enrolled.link_skill()?;
    enrolled.run(ProfileOperation::Apply)?;
    let installed = read_value(&entry)?;
    symlink(&enrolled.home, &enrolled.layout.skill("demo").join("out"))?;
    let refused = enrolled
        .run(ProfileOperation::Rollback)
        .err()
        .ok_or("a skill that leads outside its folder was accepted")?;
    assert!(refused.to_string().contains("`demo`"), "{refused}");
    assert_eq!(read_value(&entry)?, installed);
    Ok(())
}

#[test]
fn activation_ignores_what_programs_left_in_a_downloaded_skill() -> Test {
    let enrolled = Enrolled::new()?;
    let sha = "a".repeat(40);
    fs::write(
        enrolled.layout.skill("demo").join("SKILL.md"),
        format!(
            "---\nname: demo\ndescription: Test skill\nsource:\n  repo: acme/skills\n  path: skills/demo\n  ref: HEAD\n  sha: \"{sha}\"\n---\n"
        ),
    )?;
    enrolled.commit()?;
    let download = enrolled.layout.download("demo", &sha);
    fs::create_dir_all(&download)?;
    fs::write(download.join("SKILL.md"), "---\nname: demo\n---\n")?;
    let recorded = enrolled.layout.download_hash("demo", &sha);
    fs::write(
        recorded,
        format!("{}\nskills/demo\n", hash::contents(&download)?),
    )?;

    enrolled.run(ProfileOperation::Apply)?;
    enrolled.run(ProfileOperation::Rollback)?;
    fs::write(download.join(".DS_Store"), "Finder")?;
    enrolled.run(ProfileOperation::Apply)?;
    let skill = enrolled.home.join(".claude/skills/demo");
    assert!(skill.join("SKILL.md").is_file());
    Ok(())
}

#[test]
fn activation_reuses_a_snapshot_programs_left_files_in() -> Test {
    let enrolled = Enrolled::new()?;
    // Finder rewrites its own file, even one somebody committed.
    fs::write(enrolled.layout.skill("demo").join(".DS_Store"), "committed")?;
    enrolled.commit()?;
    enrolled.run(ProfileOperation::Apply)?;
    let skill = enrolled.home.join(".claude/skills/demo");
    fs::write(skill.join(".DS_Store"), "Finder")?;
    fs::create_dir(skill.join("__pycache__"))?;
    fs::write(skill.join("__pycache__/run.cpython-313.pyc"), "Python")?;
    enrolled.run(ProfileOperation::Rollback)?;
    enrolled.run(ProfileOperation::Apply)?;

    fs::write(skill.join("notes.txt"), "written by the skill")?;
    enrolled.run(ProfileOperation::Rollback)?;
    let refused = enrolled
        .run(ProfileOperation::Apply)
        .err()
        .ok_or("a changed snapshot was reused")?;
    assert!(
        refused.to_string().contains("skills/demo/notes.txt"),
        "{refused}"
    );
    Ok(())
}

#[test]
fn a_receipt_reads_back_in_the_order_of_its_plan() -> Test {
    let enrolled = Enrolled::new()?;
    let mut plan = preview::preview_revision(&enrolled.ctx, "HEAD")?.value;
    // A folder `CLAUDE_CONFIG_DIR` can name: `.claude-work/` sorts before
    // `.claude/` as text and after it as a path.
    let path = enrolled.home.join(".claude-work/settings.json");
    plan.managed_elements.push(super::super::ManagedElement {
        provider: receipt::Provider::Claude,
        kind: receipt::Kind::Model,
        skill_id: None,
        path,
        before: TargetValue::Missing,
        after: TargetValue::File(b"opus".to_vec()),
    });
    plan.managed_elements.sort_by(|a, b| a.path.cmp(&b.path));
    let id = new_id();
    save_receipt(&enrolled.layout, &plan, &id)?;

    let read = receipt::read_receipt(&enrolled.layout, &id)?;
    let read: Vec<_> = read.targets.into_iter().map(|target| target.path).collect();
    let planned: Vec<_> = plan
        .managed_elements
        .into_iter()
        .map(|item| item.path)
        .collect();
    assert_eq!(read, planned);
    Ok(())
}
