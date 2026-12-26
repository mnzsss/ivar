#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

#[test]
fn rank_keeps_the_global_pool_and_falls_back_without_observations() {
    let entry = |id: &str, scope: &str| RankEntry {
        id: id.into(),
        scope: scope.into(),
        name: "worker-tests".into(),
        description: "Write tests for workers".into(),
        observed_repo: None,
    };
    let entries = vec![
        entry("skill:global:worker-tests", "user"),
        entry("skill:repo:service:worker-tests", "repo:service"),
    ];
    let local = rank("worker tests", entries.clone(), Some("service"), None);
    assert_eq!(local[0].id, "skill:repo:service:worker-tests");
    assert_eq!(local.len(), 2);
    let flat = rank("worker tests", entries, None, None);
    assert_eq!(flat.len(), 2);
    assert_eq!(flat[0].id, "skill:global:worker-tests");
    assert!(
        flat.iter()
            .all(|row| !row.reasons.iter().any(|r| r.starts_with("observed:")))
    );
}

#[test]
fn category_and_phase_are_bounded_ordering_signals() {
    let q = std::collections::BTreeSet::from(["workers".to_owned()]);
    let tied = [
        ("a", vec!["testing".to_owned()]),
        ("b", vec!["workers".to_owned()]),
    ];
    let mut ordered = tied.map(|(id, path)| (category_boost(&q, &path), id));
    ordered.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(b.1)));
    assert_eq!(ordered, [(2, "b"), (0, "a")]);
    assert_eq!(
        phase_boost(Some(SkillPhase::Plan), "plan requirements and tasks"),
        1
    );
    assert_eq!(
        phase_boost(Some(SkillPhase::Execution), "plan requirements and tasks"),
        0
    );
    assert_eq!(phase_boost(None, "plan requirements and tasks"), 0);
}

#[test]
fn flat_control_uses_the_same_pool_and_top_eight_limit() {
    let entries = (0..10)
        .map(|n| RankEntry {
            id: format!("skill:{n}"),
            scope: if n == 9 { "repo:service" } else { "user" }.into(),
            name: "workers".into(),
            description: if n == 9 { "implement" } else { "review" }.into(),
            observed_repo: None,
        })
        .collect::<Vec<_>>();
    let flat = rank_with_mode(
        "workers workers",
        entries.clone(),
        Some("service"),
        Some(SkillPhase::Execution),
        true,
    );
    let ranked = rank(
        "workers workers",
        entries,
        Some("service"),
        Some(SkillPhase::Execution),
    );
    let ids = |rows: &[RankedSkill]| rows.iter().map(|row| row.id.clone()).collect::<Vec<_>>();
    assert_eq!(
        ids(&flat),
        (0..8).map(|n| format!("skill:{n}")).collect::<Vec<_>>()
    );
    assert_eq!(
        ids(&ranked),
        [9, 0, 1, 2, 3, 4, 5, 6].map(|n| format!("skill:{n}"))
    );
    let expected = "skill:9";
    assert_eq!(flat.iter().filter(|row| row.id == expected).count(), 0);
    assert_eq!(ranked.iter().filter(|row| row.id == expected).count(), 1);
    assert!(
        flat.iter()
            .all(|row| row.score == 4 && row.category.is_empty())
    );
}

fn write_skill(root: &Utf8Path, directory: &str, metadata: &str) -> Utf8PathBuf {
    let dir = root.join(directory);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("SKILL.md");
    std::fs::write(&path, format!("---\n{metadata}\n---\nPRIVATE BODY\n")).unwrap();
    path
}

#[test]
fn outside_hall_json_includes_native_home_skills_with_unknown_exposure() {
    let (_cwd_dir, cwd) = crate::test_support::hall_root();
    let (_home_dir, home) = crate::test_support::hall_root();
    write_skill(
        &home,
        ".agents/skills/workers",
        "name: workers\ndescription: Test workers",
    );
    let ctx = Ctx::new(cwd).with_home(Some(home));
    let mut input = SkillCategoryInput {
        query: "workers".into(),
        repo: None,
        phase: None,
    };
    let json = serde_json::to_value(
        suggest(
            &ctx,
            SkillCategoryInput {
                query: input.query.clone(),
                repo: None,
                phase: None,
            },
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(json["schema"], "ivar.context.skills/1");
    assert!(json.get("flat_candidates").is_none());
    assert_eq!(json["repo"], serde_json::Value::Null);
    assert_eq!(json["phase"], serde_json::Value::Null);
    assert_eq!(json["history"], "unknown");
    assert_eq!(json["candidates"][0]["scope"], "user");
    assert_eq!(json["candidates"][0]["name"], "workers");
    assert_eq!(json["candidates"][0]["exposure"], "unknown");
    assert!(!json.to_string().contains("PRIVATE BODY"));
    input.repo = Some("service".into());
    assert!(suggest(&ctx, input).is_err());
}

#[test]
fn disabled_hall_skills_are_excluded_with_missing_history() {
    let (_dir, root) = crate::test_support::seeded_hall();
    let layout = Layout::discover(&root).unwrap().unwrap();
    write_skill(&layout.hall_skills(), "disabled", "name: workers disabled");
    write_skill(&layout.hall_skills_local(), "enabled-a", "name: workers");
    write_skill(
        &layout.hall_skills_local(),
        "enabled-b",
        "name: workers\ndescription: plan",
    );
    crate::store::skill::write_disabled(
        &root,
        &crate::store::skill::DisabledSkills {
            disabled: BTreeSet::from(["disabled".into()]),
        },
    )
    .unwrap();
    let path = layout.memory_db();
    if path.is_file() {
        std::fs::remove_file(&path).unwrap();
    }
    let report = evaluate(
        &Ctx::new(root),
        SkillCategoryInput {
            query: "workers disabled".into(),
            repo: None,
            phase: Some(SkillPhase::Plan),
        },
    )
    .unwrap()
    .value;
    assert_eq!(report.history, "unknown");
    let flat = report.flat_candidates.unwrap();
    assert_eq!(report.candidates.len(), 2);
    assert_eq!(flat.len(), 2);
    assert_eq!(report.candidates[0].description, "plan");
    assert_eq!(flat[0].description, "");
    assert_eq!(report.candidates[0].id, flat[1].id);
    assert_eq!(report.candidates[1].id, flat[0].id);
    assert!(!path.exists());
}

#[test]
fn homonyms_require_a_direct_path_and_disputed_repos_supply_no_boost() {
    let (_dir, root) = crate::test_support::seeded_hall();
    let layout = Layout::discover(&root).unwrap().unwrap();
    let a = write_skill(
        &layout.hall_skills(),
        "workers",
        "name: workers\nuses: mcp__server__*",
    );
    let (_home_dir, home) = crate::test_support::hall_root();
    write_skill(&home, ".agents/skills/workers", "name: workers");
    let scan = scan::walk_for_skill_ranking(Some(&layout), &[], Some(&home));
    let skills = inventory(&scan);
    let sources: Vec<_> = skills.iter().map(|s| s.source).collect();
    let locations = skills
        .iter()
        .map(|s| (s.source.id.clone(), s.location()))
        .collect();
    let index = UsageIndex::direct(&sources, &locations);
    let read = serde_json::json!({"tool": "Read", "path": a}).to_string();
    let named = r#"{"tool":"Skill","input":{"skill":"workers"}}"#;
    let declared = r#"{"tool":"mcp__server__test"}"#;
    assert!(index.direct_skill(4, named).is_none());
    assert!(index.direct_skill(4, declared).is_none());
    assert!(index.direct_skill(6, &read).is_none());
    let id = index.direct_skill(2, &read).unwrap();
    let db = crate::store::memory::db::MemoryDb::open(layout.memory_db().as_std_path()).unwrap();
    for (event, repo) in [("first", "service"), ("second", "another")] {
        db.conn().execute(
            "INSERT INTO observations (event_id, source_event, occurred_at, native_session_id, provider, ivar_version, repo, importance, body)
             VALUES (?1, 'session.tool', ?2, 'test', 'claude', 'test', ?3, 2, ?4)",
            rusqlite::params![event, crate::domain::session::rfc3339_now(), repo, read],
        ).unwrap();
        let history = observed_repos(&layout, &index).unwrap();
        assert!(history[&id].contains(repo));
        let entry = RankEntry {
            id: id.clone(),
            scope: "hall".into(),
            name: "workers".into(),
            description: "test".into(),
            observed_repo: unique_repo(&history[&id]).cloned(),
        };
        let ranked = rank(
            "workers",
            vec![entry],
            Some("service"),
            Some(SkillPhase::Plan),
        );
        assert_eq!(
            ranked[0].reasons.iter().any(|r| r == "observed:repo"),
            repo == "service"
        );
    }
}

#[test]
fn explicit_phase_and_resolved_repo_can_reorder_the_same_candidates() {
    let entry = |repo: &str, description: &str| RankEntry {
        id: format!("skill:{repo}"),
        scope: format!("repo:{repo}"),
        name: "workers".into(),
        description: description.into(),
        observed_repo: None,
    };
    let entries = vec![entry("a", "plan"), entry("b", "test")];
    assert_eq!(
        rank("workers", entries.clone(), Some("b"), None)[0].id,
        "skill:b"
    );
    assert_eq!(
        rank("workers", entries.clone(), Some("a"), None)[0].id,
        "skill:a"
    );
    assert_eq!(
        rank(
            "workers",
            entries.clone(),
            None,
            Some(SkillPhase::Execution)
        )[0]
        .id,
        "skill:b"
    );
    assert_eq!(
        rank("workers", entries, None, Some(SkillPhase::Plan))[0].id,
        "skill:a"
    );
}

#[test]
fn canonical_files_and_verified_projection_aliases_share_one_identity() {
    let (_dir, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root);
    let manifest = read_manifest(&layout).unwrap();
    let source = write_skill(&layout.hall_skills(), "workers", "name: workers");
    let view = layout
        .ivar_dir()
        .join("sessions/00000000-0000-0000-0000-000000000940");
    fs::ensure_dir(&view).unwrap();
    SessionState::new(Provider::ClaudeCode, "2026-12-26T00:00:00Z")
        .write(&view)
        .unwrap();
    let home = layout.ivar_dir().join("test-home");
    let native = home.join(".agents/skills");
    fs::ensure_dir(&native).unwrap();
    fs::create_symlink(source.parent().unwrap(), &native.join("workers")).unwrap();
    crate::action::session::repo_skills::materialise(
        &layout,
        &manifest,
        Provider::ClaudeCode,
        &view,
        Some(&home),
        None,
        &|_| true,
    )
    .unwrap();
    let ctx = Ctx::new(view).with_home(Some(home));
    let report = suggest(
        &ctx,
        SkillCategoryInput {
            query: "workers".into(),
            repo: None,
            phase: None,
        },
    )
    .unwrap()
    .value;
    assert_eq!(report.candidates.len(), 1);
    assert_eq!(report.candidates[0].scope, "hall");
    assert_eq!(report.candidates[0].exposure, "available");
}

#[test]
fn a_verified_root_link_bypasses_the_session_profile() {
    let (_dir, root) = crate::test_support::seeded_hall();
    let layout = Layout::at(root.clone());
    let source = write_skill(&layout.hall_skills(), "workers", "name: workers");
    let view = layout
        .ivar_dir()
        .join("sessions/00000000-0000-0000-0000-000000000941");
    fs::ensure_dir(&view).unwrap();
    let mut state = SessionState::new(Provider::ClaudeCode, "2026-12-26T00:00:00Z");
    state.profile = Some("lean".into());
    state.write(&view).unwrap();
    let manifest_path = root.join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["context"] =
        serde_json::json!({"profiles": {"lean": {"skills": {"deny": ["workers"]}}}});
    std::fs::write(&manifest_path, manifest.to_string()).unwrap();
    let ctx = Ctx::new(view);
    let candidates = || {
        suggest(
            &ctx,
            SkillCategoryInput {
                query: "workers".into(),
                repo: None,
                phase: None,
            },
        )
        .unwrap()
        .value
        .candidates
    };
    assert!(candidates().is_empty());

    manifest["skills"] = serde_json::json!({"expose_at_root": true});
    std::fs::write(&manifest_path, manifest.to_string()).unwrap();
    assert!(candidates().is_empty());

    let root_skills = root.join(Provider::ClaudeCode.skills_dir());
    write_skill(&root_skills, "workers", "name: workers");
    assert!(candidates().is_empty());
    std::fs::remove_dir_all(root_skills.join("workers")).unwrap();

    fs::create_symlink(source.parent().unwrap(), &root_skills.join("workers")).unwrap();
    assert_eq!(candidates()[0].exposure, "available");
}
