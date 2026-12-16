use super::fixture::*;
use super::*;

#[test]
fn apply_requires_a_preview_fingerprint() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    approve_through_plan(&root);
    let ctx = Ctx::new(root.clone());

    let failure = deliver(
        &ctx,
        DeliverInput {
            feature: "checkout".to_owned(),
            preview: false,
            land: false,
            fingerprint: None,
            global_metadata: PullRequestMetadata::default(),
            repo_overrides: Vec::new(),
            only: Vec::new(),
            skip_memory_review: None,
            no_plan: None,
        },
    )
    .unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
    assert_eq!(failure.code, "deliver.preview_required");
}

#[test]
fn apply_is_rejected_when_the_state_has_drifted_since_the_preview() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    approve_through_plan(&root);
    let ctx = Ctx::new(root.clone());
    let approved = deliver(&ctx, preview_input("checkout")).unwrap();
    let fingerprint = approved.value.preview.fingerprint.clone();

    // Drift: one more commit lands on the feature branch.
    let worktree = Layout::at(root.clone()).repo_worktree(
        &RepoName::new("api").unwrap(),
        &BranchName::new("checkout").unwrap(),
    );
    std::fs::write(worktree.join("more.md"), "more\n").unwrap();
    git(&worktree, &["add", "more.md"]);
    git(&worktree, &["commit", "-m", "more"]);

    let failure = deliver(&ctx, apply_input("checkout", &fingerprint)).unwrap_err();

    assert_eq!(failure.status, Status::Blocked);
    assert_eq!(failure.code, "deliver.fingerprint_mismatch");
    assert!(
        failure
            .fix_actions
            .iter()
            .any(|fix| fix.code == "deliver.re_preview"),
        "the fix must re-run the preview: {:?}",
        failure.fix_actions
    );
    // Nothing was pushed.
    assert!(remote_ref(&origin_of(&root, "api"), "checkout").is_none());
}

#[test]
fn a_placeholder_fingerprint_does_not_reveal_the_current_one() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    approve_through_plan(&root);
    let ctx = Ctx::new(root.clone());
    let current = deliver(&ctx, preview_input("checkout"))
        .unwrap()
        .value
        .preview
        .fingerprint
        .clone();

    let failure = deliver(&ctx, apply_input("checkout", "x")).unwrap_err();

    assert_eq!(failure.code, "deliver.fingerprint_malformed");
    let surface = serde_json::to_string(&failure).unwrap();
    assert!(
        !surface.contains(&current),
        "the refusal must not hand out a fingerprint no human reviewed: {surface}"
    );
    assert!(
        !surface.contains("since the preview was approved"),
        "the refusal must not claim a preview was approved: {surface}"
    );
    assert!(surface.contains("deliver.re_preview"));
}

#[test]
fn an_empty_or_blank_fingerprint_is_preview_required() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    approve_through_plan(&root);
    let ctx = Ctx::new(root.clone());

    for blank in ["", "   "] {
        let failure = deliver(&ctx, apply_input("checkout", blank)).unwrap_err();
        assert_eq!(failure.status, Status::Blocked);
        assert_eq!(failure.code, "deliver.preview_required", "{blank:?}");
    }
}

#[test]
fn apply_with_different_options_is_refused_as_an_options_mismatch() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    approve_through_plan(&root);
    let ctx = Ctx::new(root.clone());
    let current = deliver(&ctx, preview_input("checkout"))
        .unwrap()
        .value
        .preview
        .fingerprint
        .clone();

    let mut named = apply_input("checkout", &current);
    named.global_metadata.title = Some("docs: x".to_owned());
    let mut landing = apply_input("checkout", &current);
    landing.land = true;
    let mut only = apply_input("checkout", &current);
    only.only = vec!["api".to_owned()];

    for input in [named, landing, only] {
        let failure = deliver(&ctx, input).unwrap_err();
        assert_eq!(failure.status, Status::Blocked);
        assert_eq!(failure.code, "deliver.fingerprint_options_mismatch");
        let surface = serde_json::to_string(&failure).unwrap();
        assert!(!surface.contains("drifted"), "{surface}");
        assert!(surface.contains("--name"), "{surface}");
        let (state, _) = current.split_once('.').unwrap();
        assert!(
            !surface.contains(state),
            "the refusal must not reveal the preview part: {surface}"
        );
        assert!(
            failure
                .fix_actions
                .iter()
                .any(|fix| fix.code == "deliver.re_preview")
        );
    }
}

// -- apply: pushing -------------------------------------------------------

#[test]
fn the_human_apply_surface_reports_each_push() {
    let outcome = DeliverOutcome {
        root: Utf8PathBuf::from("/hall"),
        preview: DeliveryPreview {
            feature: FeatureName::new("checkout").unwrap(),
            mode: DeliveryMode::Push,
            plan_gate: GateState::Approved,
            plan_identity: None,
            repos: vec![delivery_repo("api", vec![])],
            tree_blockers: Vec::new(),
            memory_review: MemoryReviewGate::Reviewed,
            run: Default::default(),
            contracts: Vec::new(),
            fingerprint: "abc123".to_owned(),
        },
        blockers: Vec::new(),
        apply_command: None,
        pushes: vec![
            PushResult {
                repo: RepoName::new("api").unwrap(),
                ok: true,
                detail: None,
                pr: Some(PullRequestRef {
                    number: 7,
                    url: "https://github.com/acme/api/pull/7".to_owned(),
                    draft: true,
                }),
                fix: None,
            },
            PushResult {
                repo: RepoName::new("web").unwrap(),
                ok: false,
                detail: Some("remote did not answer".to_owned()),
                pr: None,
                fix: None,
            },
        ],
        land: Vec::new(),
        checks: Vec::new(),
        contract_results: Vec::new(),
    };

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();

    let rendered = String::from_utf8(out).unwrap();
    assert!(rendered.contains("Delivered `checkout` in /hall (fingerprint abc123):"));
    assert!(rendered.contains("  api: pushed — PR #7 (draft) https://github.com/acme/api/pull/7"));
    assert!(rendered.contains("  web: not pushed — remote did not answer"));

    let json = serde_json::to_value(&outcome).unwrap();
    assert_eq!(
        json["pushes"][0]["pr"],
        serde_json::json!({"number": 7, "url": "https://github.com/acme/api/pull/7", "draft": true})
    );
    assert!(json["pushes"][1].get("pr").is_none());
}

/// The short path's sharp edge, closed at the surface that matters. A feature
/// that approved `plan` while `requirements.md` did not exist may deliver.
/// Once `requirements.md` appears unapproved, that approval no longer holds,
/// and `deliver` has to refuse rather than ship on a gate `plan approve` would
/// now decline to grant.
#[test]
fn deliver_refuses_once_an_upstream_artifact_appears_after_approval() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let ctx = Ctx::new(root.clone());

    // Short path: scaffold and approve the plan gate alone.
    crate::action::plan::create::create(
        &ctx,
        crate::action::plan::create::CreateInput {
            feature: "checkout".to_owned(),
            artifacts: vec![crate::action::plan::Artifact::Plan],
        },
    )
    .unwrap();
    crate::action::plan::approve::approve(
        &ctx,
        crate::action::plan::approve::ApproveInput {
            feature: "checkout".to_owned(),
            gate: "plan".to_owned(),
        },
    )
    .unwrap();
    assert_eq!(
        deliver(&ctx, preview_input("checkout"))
            .unwrap()
            .value
            .preview
            .plan_gate,
        GateState::Approved
    );

    // The upstream artifact appears, unapproved.
    crate::infra::fs::write_text(
        &Layout::at(root.clone())
            .plan_dir(&FeatureName::new("checkout").unwrap())
            .join("requirements.md"),
        "# Requirements\n",
    )
    .unwrap();

    let preview = deliver(&ctx, preview_input("checkout")).unwrap();
    assert_eq!(preview.value.preview.plan_gate, GateState::NeedsRevision);

    let failure = deliver(
        &ctx,
        apply_input("checkout", &preview.value.preview.fingerprint),
    )
    .unwrap_err();
    assert_eq!(failure.code, "deliver.plan_not_approved");
}

/// `deliver` read `approvals.json` raw, which answers a question about the
/// last command that wrote it rather than about the feature as it stands. A
/// plan.md edited after approval was reported `needs-revision` by
/// `ivar plan status` and shipped by `deliver` anyway — the tool enforcing one
/// rule and reporting another.
#[test]
fn deliver_refuses_a_plan_edited_after_it_was_approved() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let ctx = Ctx::new(root.clone());
    approve_through_plan(&root);

    assert_eq!(
        deliver(&ctx, preview_input("checkout"))
            .unwrap()
            .value
            .preview
            .plan_gate,
        GateState::Approved
    );

    // A human rewrites the plan after approving it.
    let layout = Layout::at(root.clone());
    let plan_path = layout
        .plan_dir(&FeatureName::new("checkout").unwrap())
        .join("plan.md");
    let body = crate::infra::fs::read_text(&plan_path).unwrap().unwrap();
    crate::infra::fs::write_text(&plan_path, &format!("{body}\nrewritten\n")).unwrap();

    let preview = deliver(&ctx, preview_input("checkout")).unwrap();
    assert_eq!(preview.value.preview.plan_gate, GateState::NeedsRevision);

    let failure = deliver(
        &ctx,
        apply_input("checkout", &preview.value.preview.fingerprint),
    )
    .unwrap_err();
    assert_eq!(failure.code, "deliver.plan_not_approved");
}

fn apply_without_fingerprint() -> DeliverInput {
    DeliverInput {
        preview: false,
        ..preview_input("checkout")
    }
}

fn assert_refused_until_plan_approved(root: &Utf8PathBuf, input: DeliverInput) -> String {
    let failure = deliver(&Ctx::new(root.clone()), input).unwrap_err();
    let text = failure_text(&failure);
    assert!(text.contains("ivar plan approve checkout plan"), "{text}");
    text
}

#[test]
fn apply_is_refused_while_the_plan_gate_is_not_approved() {
    let (_guard, root) = hall_with_promoted(&["api"]);

    let text = assert_refused_until_plan_approved(&root, apply_without_fingerprint());

    assert!(text.contains("plan"), "{text}");
}

#[test]
fn apply_is_refused_even_with_a_matching_fingerprint_while_the_gate_is_pending() {
    let (_guard, root) = hall_with_promoted(&["api"]);

    // A fingerprint straight off the preview — the drift gate is satisfied, and
    // the plan gate still refuses. The two are independent.
    let fp = preview_json(&root, preview_input("checkout"))["preview"]["fingerprint"]
        .as_str()
        .unwrap()
        .to_owned();

    assert_refused_until_plan_approved(&root, apply_input("checkout", &fp));
}

#[test]
fn approving_only_the_upstream_gates_is_not_enough() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    let ctx = Ctx::new(root.clone());
    crate::action::plan::create::create(
        &ctx,
        crate::action::plan::create::CreateInput {
            feature: "checkout".to_owned(),
            artifacts: Vec::new(),
        },
    )
    .unwrap();
    for gate in ["requirements", "analysis"] {
        crate::action::plan::approve::approve(
            &ctx,
            crate::action::plan::approve::ApproveInput {
                feature: "checkout".to_owned(),
                gate: gate.to_owned(),
            },
        )
        .unwrap();
    }

    assert_refused_until_plan_approved(&root, apply_without_fingerprint());
}

#[test]
fn invalidating_the_plan_gate_closes_delivery_again() {
    let (_guard, root) = hall_with_promoted(&["api"]);
    approve_through_plan(&root);

    crate::action::plan::approve::invalidate(
        &Ctx::new(root.clone()),
        crate::action::plan::approve::InvalidateInput {
            feature: "checkout".to_owned(),
            gate: "plan".to_owned(),
        },
    )
    .unwrap();

    assert_refused_until_plan_approved(&root, apply_without_fingerprint());
}

#[test]
fn approving_the_plan_after_a_preview_drifts_the_fingerprint() {
    let (_guard, root) = hall_with_promoted(&["api"]);

    let stale = preview_json(&root, preview_input("checkout"))["preview"]["fingerprint"]
        .as_str()
        .unwrap()
        .to_owned();
    approve_through_plan(&root);

    // The gate state is part of what the human approved, so crossing it
    // is drift like any other — the preview has to be taken again.
    let failure = deliver(&Ctx::new(root.clone()), apply_input("checkout", &stale)).unwrap_err();
    let text = failure_text(&failure);
    assert!(text.contains("does not match the current state"), "{text}");
}
