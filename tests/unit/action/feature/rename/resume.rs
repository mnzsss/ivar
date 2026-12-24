use super::*;

#[test]
fn test_resume_forward_from_every_checkpoint() {
    let checkpoints = [
        steps::Step::Initialize,
        steps::Step::RenameBranches,
        steps::Step::MoveWorktrees,
        steps::Step::RemoteOps,
        steps::Step::MoveFeatureDir,
        steps::Step::UpdateChildren,
        steps::Step::MoveSessions,
    ];

    for (idx, &step_checkpoint) in checkpoints.iter().enumerate() {
        let old_name_str = format!("fw-old-{idx}");
        let new_name_str = format!("fw-new-{idx}");
        let new_branch_str = format!("feat/fw-new-b-{idx}");

        let tc = setup_test_hall(&old_name_str, &new_name_str, &new_branch_str);
        let git = git::System;
        let plan = build_test_plan(&tc, &git);

        for &s in &checkpoints[..idx] {
            steps::perform_step(&tc.layout, &tc.manifest, &git, &plan, s).unwrap();
        }

        let m_path = steps::marker_path(&plan);
        if let Some(parent) = m_path.parent() {
            fs::ensure_dir(parent).unwrap();
        }
        let transition = steps::Transition {
            version: 1,
            plan: plan.clone(),
            direction: steps::Direction::Forward,
            step: step_checkpoint,
        };
        json::write_canonical(&m_path, &transition).unwrap();

        let report = steps::resume(&tc.layout, &tc.manifest, &git, &m_path, transition).unwrap();
        assert!(report.is_clean());

        assert!(Feature::read(&tc.layout, &tc.old_name).unwrap().is_none());
        let updated = Feature::read(&tc.layout, &tc.new_name).unwrap().unwrap();
        assert_eq!(updated.name, tc.new_name);
        assert_eq!(updated.branch, tc.new_branch);

        for repo_plan in &plan.repos {
            assert!(fs::is_dir(&repo_plan.new_worktree).unwrap());
        }

        let child_name = FeatureName::new("child-feat").unwrap();
        let child = Feature::read(&tc.layout, &child_name).unwrap().unwrap();
        assert_eq!(child.parent, Some(tc.new_name.clone()));

        let sessions = lookup::list_feature(&tc.layout, &tc.new_name).unwrap();
        assert_eq!(sessions.len(), 1);
        let s_ref = &sessions[0];
        assert_eq!(
            s_ref.state.as_ref().unwrap().feature,
            Some(tc.new_name.clone())
        );
        assert!(fs::is_dir(&s_ref.view_dir).unwrap());

        assert!(fs::is_dir(&plan.new_dir).unwrap());
        assert!(!fs::is_dir(&plan.old_dir).unwrap());

        assert!(!fs::is_file(&m_path).unwrap());
        assert!(!fs::is_file(&plan.old_dir.join(".renaming")).unwrap());
        assert!(!fs::is_file(&plan.new_dir.join(".renaming")).unwrap());
    }
}

#[test]
fn test_resume_rollback_from_every_checkpoint() {
    let checkpoints = [
        steps::Step::Initialize,
        steps::Step::RenameBranches,
        steps::Step::MoveWorktrees,
        steps::Step::RemoteOps,
        steps::Step::MoveFeatureDir,
        steps::Step::UpdateChildren,
        steps::Step::MoveSessions,
    ];

    for (idx, &step_checkpoint) in checkpoints.iter().enumerate() {
        let old_name_str = format!("rb-old-{idx}");
        let new_name_str = format!("rb-new-{idx}");
        let new_branch_str = format!("feat/rb-new-b-{idx}");

        let tc = setup_test_hall(&old_name_str, &new_name_str, &new_branch_str);
        let git = git::System;
        let plan = build_test_plan(&tc, &git);

        for &s in &checkpoints[..=idx] {
            steps::perform_step(&tc.layout, &tc.manifest, &git, &plan, s).unwrap();
        }

        let m_path = steps::marker_path(&plan);
        if let Some(parent) = m_path.parent() {
            fs::ensure_dir(parent).unwrap();
        }
        let transition = steps::Transition {
            version: 1,
            plan: plan.clone(),
            direction: steps::Direction::RollingBack,
            step: step_checkpoint,
        };
        json::write_canonical(&m_path, &transition).unwrap();

        let res = steps::resume(&tc.layout, &tc.manifest, &git, &m_path, transition);
        assert!(res.is_err());
        let err = res.unwrap_err();
        assert_eq!(err.status, Status::Blocked);
        assert_eq!(err.code, "rename.rolled_back");

        assert!(Feature::read(&tc.layout, &tc.new_name).unwrap().is_none());
        let restored = Feature::read(&tc.layout, &tc.old_name).unwrap().unwrap();
        assert_eq!(restored.name, tc.old_name);
        assert_eq!(restored.branch, tc.old_branch);

        for repo_plan in &plan.repos {
            assert!(fs::is_dir(&repo_plan.old_worktree).unwrap());
        }

        let child_name = FeatureName::new("child-feat").unwrap();
        let child = Feature::read(&tc.layout, &child_name).unwrap().unwrap();
        assert_eq!(child.parent, Some(tc.old_name.clone()));

        let sessions = lookup::list_feature(&tc.layout, &tc.old_name).unwrap();
        assert_eq!(sessions.len(), 1);
        let s_ref = &sessions[0];
        assert_eq!(
            s_ref.state.as_ref().unwrap().feature,
            Some(tc.old_name.clone())
        );
        assert!(fs::is_dir(&s_ref.view_dir).unwrap());

        assert!(fs::is_dir(&plan.old_dir).unwrap());
        assert!(!fs::is_dir(&plan.new_dir).unwrap());

        assert!(!fs::is_file(&m_path).unwrap());
        assert!(!fs::is_file(&plan.old_dir.join(".renaming")).unwrap());
        assert!(!fs::is_file(&plan.new_dir.join(".renaming")).unwrap());
    }
}

/// A rename that crashed after writing its marker left the routing state
/// unheld, so a writer could reserve the packet before the retry. The retry must
/// look at the reservations again rather than resume past them.
#[test]
fn resuming_a_pending_rename_refuses_while_a_writer_holds_the_old_name() {
    let tc = setup_test_hall("pend-old", "pend-new", "feat/pend-new-b");
    let git = git::System;
    let plan = build_test_plan(&tc, &git);
    let marker = plan.old_dir.join(".renaming");
    let transition = steps::Transition {
        version: 1,
        plan: plan.clone(),
        direction: steps::Direction::Forward,
        step: steps::Step::Initialize,
    };
    json::write_canonical(&marker, &transition).unwrap();

    crate::store::workflow_state::transact(&tc.layout, |st, now| {
        st.select(
            &crate::store::workflow_state::Request {
                stage: "implementation".to_owned(),
                candidates: vec![crate::store::workflow_state::Candidate {
                    index: 0,
                    provider: "codex".to_owned(),
                    model: "gpt-sol".to_owned(),
                    instance: "codex".to_owned(),
                    runner: crate::domain::workflow::Runner::Harness,
                }],
                attempted: Vec::new(),
                cooldown_seconds: 300,
                writer: Some(crate::store::workflow_state::Writer {
                    feature: "pend-old".to_owned(),
                    task: "01-a".to_owned(),
                    run_id: "run-a".to_owned(),
                    plan_fingerprint: "fp".to_owned(),
                }),
            },
            now,
        );
        Ok(())
    })
    .unwrap();

    let ctx = Ctx::new(tc.layout.root().to_owned());
    let err = rename(
        &ctx,
        rename_input("pend-old", Some("pend-new"), Some("feat/pend-new-b")),
    )
    .unwrap_err();
    assert_eq!(err.status, Status::Blocked);
    assert_eq!(err.code, "rename.blocked");
    assert!(
        fs::is_file(&marker).unwrap(),
        "the marker stays for a retry"
    );
    assert!(fs::is_dir(&plan.old_dir).unwrap());
    assert!(!fs::is_dir(&plan.new_dir).unwrap());
}

/// The marker is a file, so it holds no credential; git still needs the one
/// `ivar.json` declares to go on from it, or back.
#[test]
fn a_rename_resumed_from_its_marker_uses_a_credential_the_marker_does_not_hold() {
    let mut tc = setup_test_hall("cred-old", "cred-new", "feat/cred-b");
    crate::action::feature::promote::promote(
        &Ctx::new(tc.layout.root().to_owned()),
        crate::action::feature::promote::PromoteInput {
            feature: "cred-old".to_owned(),
            repo: "api".to_owned(),
            base: None,
        },
    )
    .unwrap();
    let url = "https://me:s3cr3t@example.com/acme/api.git";
    tc.manifest = Manifest::new(
        tc.manifest.name().clone(),
        tc.manifest.providers().clone(),
        vec![crate::store::manifest::Repo::new(
            crate::domain::name::RepoName::new("api").unwrap(),
            url,
            BranchName::new("main").unwrap(),
        )],
    )
    .unwrap();
    let git = DummyRemoteGit::default();
    let mut plan = plan::build(
        &tc.layout,
        &crate::store::workflow_state::hold(&tc.layout).unwrap(),
        &tc.manifest,
        &git,
        &Feature::read(&tc.layout, &tc.old_name).unwrap().unwrap(),
        tc.new_name.clone(),
        Some(&tc.new_branch),
    )
    .unwrap()
    .0;
    plan.repos[0].old_remote_tip = Some("old-tip-sha".to_owned());
    let transition = steps::Transition {
        version: 1,
        plan,
        direction: steps::Direction::Forward,
        step: steps::Step::Initialize,
    };
    let marker = steps::marker_path(&transition.plan);
    json::write_canonical(&marker, &transition).unwrap();
    let stored = std::fs::read_to_string(&marker).unwrap();
    assert!(!stored.contains("s3cr3t"), "{stored}");

    let (marker, transition) = steps::find_transition(&tc.layout, &tc.old_name)
        .unwrap()
        .unwrap();
    let plan = transition.plan.clone();
    let report = steps::resume(&tc.layout, &tc.manifest, &git, &marker, transition).unwrap();
    steps::undo_step(
        &tc.layout,
        &tc.manifest,
        &git,
        &plan,
        steps::Step::RemoteOps,
    )
    .unwrap();

    assert_eq!(
        report.value.repos[0].remote.as_deref(),
        Some(
            "pushed branch `feat/cred-b` to https://***@example.com/acme/api.git and deleted `cred-old`"
        )
    );
    let pushed = git.pushed.lock().unwrap();
    let used: Vec<&str> = pushed.iter().map(|push| push.1.as_str()).collect();
    assert_eq!(used, [url, url], "forward, then back");
}
