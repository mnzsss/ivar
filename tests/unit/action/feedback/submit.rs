//! Unit tests for `crate::action::feedback::submit`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::str_to_string
)]

use super::*;
use crate::action::Ctx;
use crate::action::confirm::fixed_interactive;
use crate::domain::feedback::{FeedbackEntry, FeedbackKind, FeedbackStatus, Frontmatter};
use crate::error::Failure;
use crate::store::layout::Layout;
use crate::test_support::seeded_hall;
use std::sync::Mutex;

struct MockGh {
    login_result: Result<String, Failure>,
    create_result: Result<String, Failure>,
    invocations: Mutex<Vec<(Vec<String>, String)>>,
}

impl MockGh {
    fn success(url: &str) -> Self {
        Self {
            login_result: Ok("testuser".to_owned()),
            create_result: Ok(url.to_owned()),
            invocations: Mutex::new(Vec::new()),
        }
    }

    fn unauthenticated() -> Self {
        Self {
            login_result: Err(Failure::blocked(
                "github.gh_unauthenticated",
                "not logged in",
            )),
            create_result: Err(Failure::blocked(
                "github.gh_unauthenticated",
                "not logged in",
            )),
            invocations: Mutex::new(Vec::new()),
        }
    }
}

impl GhClient for MockGh {
    fn gh_login(&self) -> Result<String, Failure> {
        self.login_result.clone()
    }

    fn gh_issue_create(&self, repo: &str, title: &str, body: &str) -> Result<String, Failure> {
        self.invocations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((
                vec![
                    "issue".into(),
                    "create".into(),
                    "--repo".into(),
                    repo.into(),
                    "--title".into(),
                    title.into(),
                ],
                body.into(),
            ));
        self.create_result.clone()
    }
}

fn seed_entry(layout: &Layout, id: &str, status: FeedbackStatus, body: &str) -> FeedbackEntry {
    let entry = FeedbackEntry {
        id: id.to_owned(),
        frontmatter: Frontmatter {
            title: "Test feedback title".to_owned(),
            kind: FeedbackKind::Bug,
            status,
            created_at: "2026-10-05T12:00:00Z".to_owned(),
            ivar_version: "0.14.0".to_owned(),
            os: "linux".to_owned(),
            arch: "x86_64".to_owned(),
            provider: Some("omp".to_owned()),
            session: Some("ses-123".to_owned()),
            feature: Some("my-feature".to_owned()),
            published_url: if status == FeedbackStatus::Published {
                Some("https://github.com/mnzsss/ivar/issues/42".to_owned())
            } else {
                None
            },
            extra: std::collections::BTreeMap::new(),
        },
        body: body.to_owned(),
    };
    crate::store::feedback::write(layout, &entry).unwrap();
    entry
}

#[test]
fn refuses_submission_when_confirm_is_non_interactive() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    seed_entry(&layout, "001-test", FeedbackStatus::Open, "body");
    let ctx = Ctx::new(root).with_confirm(crate::action::confirm::reporter(false));
    let gh = MockGh::success("https://github.com/mnzsss/ivar/issues/1");

    let err = submit_with(
        &ctx,
        SubmitInput {
            id: "001-test".into(),
            repo: None,
            mode: SubmitMode::Interactive,
        },
        &gh,
    )
    .unwrap_err();
    assert_eq!(err.code, "feedback.submit_needs_terminal");
    assert!(
        gh.invocations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    );
}

#[test]
fn declined_confirm_leaves_file_identical_and_reports_declined() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let _before = seed_entry(
        &layout,
        "001-test",
        FeedbackStatus::Open,
        "some private /home/user path",
    );
    let ctx = Ctx::new(root).with_confirm(fixed_interactive(false));
    let gh = MockGh::success("https://github.com/mnzsss/ivar/issues/1");

    let report = submit_with(
        &ctx,
        SubmitInput {
            id: "001-test".into(),
            repo: None,
            mode: SubmitMode::Interactive,
        },
        &gh,
    )
    .unwrap();
    assert_eq!(
        report.value,
        SubmitReport::Declined {
            id: "001-test".into()
        }
    );

    let after = crate::store::feedback::read(&layout, "001-test")
        .unwrap()
        .unwrap();
    assert_eq!(after.frontmatter.status, FeedbackStatus::Open);
    assert_eq!(after.frontmatter.published_url, None);
    assert!(
        gh.invocations
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    );
}

#[test]
fn publishes_via_gh_and_updates_status_and_published_url() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    seed_entry(&layout, "001-test", FeedbackStatus::Open, "bug details");
    let ctx = Ctx::new(root).with_confirm(fixed_interactive(true));
    let gh = MockGh::success("https://github.com/mnzsss/ivar/issues/99");

    let report = submit_with(
        &ctx,
        SubmitInput {
            id: "001-test".into(),
            repo: None,
            mode: SubmitMode::Interactive,
        },
        &gh,
    )
    .unwrap();
    assert_eq!(
        report.value,
        SubmitReport::Published {
            id: "001-test".into(),
            url: "https://github.com/mnzsss/ivar/issues/99".into()
        }
    );

    let updated = crate::store::feedback::read(&layout, "001-test")
        .unwrap()
        .unwrap();
    assert_eq!(updated.frontmatter.status, FeedbackStatus::Published);
    assert_eq!(
        updated.frontmatter.published_url,
        Some("https://github.com/mnzsss/ivar/issues/99".into())
    );
}

#[test]
fn falls_back_to_prefilled_url_when_gh_unauthenticated() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    seed_entry(&layout, "001-test", FeedbackStatus::Open, "short body");
    let ctx = Ctx::new(root).with_confirm(fixed_interactive(true));
    let gh = MockGh::unauthenticated();

    let report = submit_with(
        &ctx,
        SubmitInput {
            id: "001-test".into(),
            repo: None,
            mode: SubmitMode::Interactive,
        },
        &gh,
    )
    .unwrap();
    match report.value {
        SubmitReport::Prefilled { id, url, body } => {
            assert_eq!(id, "001-test");
            assert!(url.starts_with("https://github.com/mnzsss/ivar/issues/new?title="));
            assert!(url.contains("&body="));
            assert_eq!(body, None);
        }
        other => panic!("expected Prefilled, got {other:?}"),
    }

    let kept = crate::store::feedback::read(&layout, "001-test")
        .unwrap()
        .unwrap();
    assert_eq!(kept.frontmatter.status, FeedbackStatus::Open);
}

#[test]
fn falls_back_to_title_only_url_when_body_exceeds_url_limit() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let long_body = "x".repeat(9000);
    seed_entry(&layout, "001-test", FeedbackStatus::Open, &long_body);
    let ctx = Ctx::new(root).with_confirm(fixed_interactive(true));
    let gh = MockGh::unauthenticated();

    let report = submit_with(
        &ctx,
        SubmitInput {
            id: "001-test".into(),
            repo: None,
            mode: SubmitMode::Interactive,
        },
        &gh,
    )
    .unwrap();
    match report.value {
        SubmitReport::Prefilled { id, url, body } => {
            assert_eq!(id, "001-test");
            assert!(url.starts_with("https://github.com/mnzsss/ivar/issues/new?title="));
            assert!(!url.contains("&body="));
            assert!(body.is_some());
        }
        other => panic!("expected Prefilled with split body, got {other:?}"),
    }
}

#[test]
fn refuses_submitting_already_published_entry() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    seed_entry(
        &layout,
        "001-test",
        FeedbackStatus::Published,
        "already published",
    );
    let ctx = Ctx::new(root).with_confirm(fixed_interactive(true));
    let gh = MockGh::success("https://github.com/mnzsss/ivar/issues/1");

    let err = submit_with(
        &ctx,
        SubmitInput {
            id: "001-test".into(),
            repo: None,
            mode: SubmitMode::Interactive,
        },
        &gh,
    )
    .unwrap_err();
    assert_eq!(err.code, "feedback.already_published");
    assert!(
        err.what
            .contains("https://github.com/mnzsss/ivar/issues/42")
    );
}

fn no_terminal(root: camino::Utf8PathBuf) -> Ctx {
    Ctx::new(root).with_confirm(crate::action::confirm::reporter(false))
}

fn input(mode: SubmitMode) -> SubmitInput {
    SubmitInput {
        id: "001-test".into(),
        repo: None,
        mode,
    }
}

fn gh_calls(gh: &MockGh) -> usize {
    gh.invocations
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .len()
}

fn preview_fingerprint(report: SubmitReport) -> String {
    match report {
        SubmitReport::Preview { fingerprint, .. } => fingerprint,
        other => panic!("expected Preview, got {other:?}"),
    }
}

#[test]
fn preview_without_a_terminal_shows_the_redacted_issue_and_publishes_nothing() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let entry = seed_entry(&layout, "001-test", FeedbackStatus::Open, "bug details");
    let gh = MockGh::success("https://github.com/mnzsss/ivar/issues/1");

    let report = submit_with(&no_terminal(root), input(SubmitMode::Preview), &gh).unwrap();

    let (title, body) = crate::action::feedback::issue_preview(
        &entry,
        &crate::action::feedback::redactions(&layout),
    );
    let expected_fp = fingerprint("001-test", DEFAULT_REPO, &title, &body).unwrap();
    assert_eq!(
        report.value,
        SubmitReport::Preview {
            id: "001-test".into(),
            repo: DEFAULT_REPO.into(),
            title,
            body,
            fingerprint: expected_fp,
            private_names: Vec::new(),
        }
    );
    assert_eq!(gh_calls(&gh), 0);
    let kept = crate::store::feedback::read(&layout, "001-test")
        .unwrap()
        .unwrap();
    assert_eq!(kept.frontmatter.status, FeedbackStatus::Open);
}

#[test]
fn fingerprint_changes_with_each_bound_field() {
    let base = fingerprint("001-a", "mnzsss/ivar", "title", "body").unwrap();
    assert_eq!(
        base,
        fingerprint("001-a", "mnzsss/ivar", "title", "body").unwrap()
    );
    for other in [
        fingerprint("002-a", "mnzsss/ivar", "title", "body").unwrap(),
        fingerprint("001-a", "other/repo", "title", "body").unwrap(),
        fingerprint("001-a", "mnzsss/ivar", "title!", "body").unwrap(),
        fingerprint("001-a", "mnzsss/ivar", "title", "body!").unwrap(),
    ] {
        assert_ne!(base, other);
    }
}

#[test]
fn apply_with_the_previewed_fingerprint_publishes_without_a_terminal() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    seed_entry(&layout, "001-test", FeedbackStatus::Open, "bug details");
    let gh = MockGh::success("https://github.com/mnzsss/ivar/issues/99");
    let ctx = no_terminal(root);
    let fp = preview_fingerprint(
        submit_with(&ctx, input(SubmitMode::Preview), &gh)
            .unwrap()
            .value,
    );

    let report = submit_with(&ctx, input(SubmitMode::Apply { fingerprint: fp }), &gh).unwrap();

    assert_eq!(
        report.value,
        SubmitReport::Published {
            id: "001-test".into(),
            url: "https://github.com/mnzsss/ivar/issues/99".into()
        }
    );
    assert_eq!(gh_calls(&gh), 1);
    let updated = crate::store::feedback::read(&layout, "001-test")
        .unwrap()
        .unwrap();
    assert_eq!(updated.frontmatter.status, FeedbackStatus::Published);
}

#[test]
fn apply_after_the_entry_changes_is_refused_and_publishes_nothing() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    seed_entry(&layout, "001-test", FeedbackStatus::Open, "bug details");
    let gh = MockGh::success("https://github.com/mnzsss/ivar/issues/99");
    let ctx = no_terminal(root);
    let fp = preview_fingerprint(
        submit_with(&ctx, input(SubmitMode::Preview), &gh)
            .unwrap()
            .value,
    );
    seed_entry(
        &layout,
        "001-test",
        FeedbackStatus::Open,
        "edited after review",
    );

    let err = submit_with(&ctx, input(SubmitMode::Apply { fingerprint: fp }), &gh).unwrap_err();

    assert_eq!(err.code, "feedback.fingerprint_mismatch");
    assert_eq!(gh_calls(&gh), 0);
    let kept = crate::store::feedback::read(&layout, "001-test")
        .unwrap()
        .unwrap();
    assert_eq!(kept.frontmatter.status, FeedbackStatus::Open);
}

#[test]
fn apply_to_another_repo_than_previewed_is_refused() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    seed_entry(&layout, "001-test", FeedbackStatus::Open, "bug details");
    let gh = MockGh::success("https://github.com/other/repo/issues/1");
    let ctx = no_terminal(root);
    let fp = preview_fingerprint(
        submit_with(&ctx, input(SubmitMode::Preview), &gh)
            .unwrap()
            .value,
    );

    let err = submit_with(
        &ctx,
        SubmitInput {
            id: "001-test".into(),
            repo: Some("other/repo".into()),
            mode: SubmitMode::Apply { fingerprint: fp },
        },
        &gh,
    )
    .unwrap_err();

    assert_eq!(err.code, "feedback.fingerprint_mismatch");
    assert_eq!(gh_calls(&gh), 0);
}

#[test]
fn a_published_entry_is_refused_in_preview_and_apply() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    seed_entry(&layout, "001-test", FeedbackStatus::Published, "done");
    let gh = MockGh::success("https://github.com/mnzsss/ivar/issues/1");
    let ctx = no_terminal(root);

    for mode in [
        SubmitMode::Preview,
        SubmitMode::Apply {
            fingerprint: "0".repeat(64),
        },
    ] {
        let err = submit_with(&ctx, input(mode), &gh).unwrap_err();
        assert_eq!(err.code, "feedback.already_published");
    }
    assert_eq!(gh_calls(&gh), 0);
}

#[test]
fn preview_warns_about_known_project_names_without_changing_the_fingerprint() {
    let (_guard, original_root) = seeded_hall();
    let root = original_root.with_file_name("project-hall");
    std::fs::rename(original_root, &root).unwrap();
    let layout = Layout::at(root.clone());
    let ctx = no_terminal(root.clone());
    let gh = MockGh::success("https://github.com/mnzsss/ivar/issues/99");
    let mut entry = seed_entry(
        &layout,
        "001-test",
        FeedbackStatus::Open,
        &format!("feature-y failed at {root}; ivar returned 42"),
    );
    entry.frontmatter.title = "Bug in repo-x".into();
    feedback_store::write(&layout, &entry).unwrap();

    let preview = || {
        submit_with(&ctx, input(SubmitMode::Preview), &gh)
            .unwrap()
            .value
    };
    let without_warning = preview();
    assert!(
        serde_json::to_value(&without_warning)
            .unwrap()
            .get("private_names")
            .is_none()
    );
    let mut human = Vec::new();
    without_warning.write_human(&mut human).unwrap();
    assert!(!String::from_utf8(human).unwrap().contains("Warning:"));

    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(layout.manifest()).unwrap()).unwrap();
    manifest["repos"] = serde_json::json!([
        {"name": "repo-x", "url": "https://github.com/example/repo-x", "default_branch": "main"},
        {"name": "ivar", "url": "https://github.com/mnzsss/ivar", "default_branch": "main"}
    ]);
    std::fs::write(layout.manifest(), manifest.to_string()).unwrap();
    std::fs::create_dir_all(layout.features_dir().join("feature-y")).unwrap();

    let with_warning = preview();
    assert_eq!(
        serde_json::to_value(&with_warning).unwrap()["private_names"],
        serde_json::json!(["feature-y", "repo-x"])
    );
    let mut human = Vec::new();
    with_warning.write_human(&mut human).unwrap();
    assert!(
        String::from_utf8(human)
            .unwrap()
            .contains("Warning: feedback mentions project names: feature-y, repo-x")
    );
    let fp = preview_fingerprint(with_warning);
    assert_eq!(fp, preview_fingerprint(without_warning));
    assert_eq!(gh_calls(&gh), 0);

    let report = submit_with(&ctx, input(SubmitMode::Apply { fingerprint: fp }), &gh).unwrap();
    assert!(matches!(report.value, SubmitReport::Published { .. }));
    assert_eq!(gh_calls(&gh), 1);
}

#[test]
fn preview_warns_about_both_configured_and_directory_hall_names() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let name = root.file_name().unwrap();
    assert_ne!(name, "acme");
    seed_entry(
        &layout,
        "001-test",
        FeedbackStatus::Open,
        &format!("The acme hall in the `{name}` directory failed."),
    );
    let gh = MockGh::unauthenticated();

    let report = submit_with(&no_terminal(root.clone()), input(SubmitMode::Preview), &gh).unwrap();
    assert_eq!(
        serde_json::to_value(report.value).unwrap()["private_names"],
        serde_json::json!(["acme", name])
    );
}
