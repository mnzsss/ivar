#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use camino::Utf8PathBuf;

use super::transition::transition_path;
use super::*;
use crate::action::feature::create::{self as feature_create, CreateInput};
use crate::action::feature::promote::{self as feature_promote, PromoteInput};
use crate::action::hall::{self, InitInput};
use crate::action::plan::create::{self as plan_create, CreateInput as PlanCreateInput};
use crate::domain::name::{BranchName, HallName, RepoName, SessionId};
use crate::domain::provider::Provider;
use crate::domain::session::SessionState;
use crate::infra::fs;
use crate::store::manifest::{Manifest, Providers, Repo};
use crate::test_support::{git, hall_root, seeded_repo};

const DISCOVERY_ID: &str = "2c6e6f1e-2d8a-4b3a-9c2a-6a7f6f9a1b2c";
const STARTED_AT: &str = "2026-01-01T00:00:00.000000000Z";

/// A hall with `api` promoted into `checkout`, and a discovery session
/// whose view dir materialises every repo read-only.
fn hall_with_discovery_session() -> (tempfile::TempDir, Utf8PathBuf) {
    let (guard, root) = hall_root();
    let ctx = Ctx::new(root.clone());
    hall::init(
        &ctx,
        &InitInput {
            path: Utf8PathBuf::from("."),
            name: Some("acme".to_owned()),
            provider: None,
            git: false,
            origin: None,
        },
    )
    .unwrap();
    crate::test_support::drop_policy_section(&root);

    let origins = root.parent().unwrap().join("origins");
    let api_origin = seeded_repo(&origins.join("api"), "main");
    let web_origin = seeded_repo(&origins.join("web"), "main");
    let layout = Layout::at(root.clone());
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![
            Repo::new(
                RepoName::new("api").unwrap(),
                api_origin.as_str(),
                BranchName::new("main").unwrap(),
            ),
            Repo::new(
                RepoName::new("web").unwrap(),
                web_origin.as_str(),
                BranchName::new("main").unwrap(),
            ),
        ],
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();

    feature_create::create(
        &ctx,
        CreateInput {
            name: "checkout".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();
    feature_promote::promote(
        &ctx,
        PromoteInput {
            feature: "checkout".to_owned(),
            repo: "api".to_owned(),
            base: None,
        },
    )
    .unwrap();

    (guard, root)
}

/// Materialise a discovery view dir with a session record, as a session
/// created outside ivar (or before session records existed) would leave.
fn discovery_view_dir(layout: &Layout) -> Utf8PathBuf {
    let session_id = SessionId::new(DISCOVERY_ID).unwrap();
    let view_dir = layout.discovery_session(&session_id);
    let manifest = Manifest::read(layout).unwrap().unwrap();
    crate::action::session::view::materialise(
        layout,
        &manifest,
        None,
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();
    let state = SessionState::new(Provider::ClaudeCode, STARTED_AT);
    state.write(&view_dir).unwrap();
    view_dir
}

/// Undo the read-only guards materialisation applied, so the TempDir can
/// clean up after the test.
fn unguard_worktrees(root: &camino::Utf8Path) {
    let repos = root.join(".ivar/repos");
    if !fs::is_dir(&repos).unwrap() {
        return;
    }
    for repo in fs::read_dir(&repos).unwrap() {
        for worktree in fs::read_dir(&repo).unwrap() {
            let _ = fs::restore_write_bits(&worktree);
        }
    }
}

/// Start a detached discovery session and return its id.
fn start_discovery_session(ctx: &Ctx) -> String {
    crate::action::session::start::start(
        ctx,
        crate::action::session::start::StartInput {
            feature: None,
            resume: false,
            provider: None,
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap()
    .value
    .session_id
}

/// Record `session` on `name`'s discovery doc without adding prose.
fn record_session_on_doc(ctx: &Ctx, name: &str, session: &str) {
    crate::action::discovery::amend::amend(
        ctx,
        crate::action::discovery::amend::AmendInput {
            name: name.to_owned(),
            content: String::new(),
            merge: false,
            expected_hash: None,
            session_id: Some(session.to_owned()),
        },
    )
    .unwrap();
}

/// Create a discovery doc and record `session` on it.
fn associate_discovery(ctx: &Ctx, name: &str, session: &str) {
    crate::action::discovery::create::create(
        ctx,
        crate::action::discovery::create::CreateInput {
            name: name.to_owned(),
            title: None,
        },
    )
    .unwrap();
    record_session_on_doc(ctx, name, session);
}

fn feature_name() -> FeatureName {
    FeatureName::new("checkout").unwrap()
}

#[test]
fn convert_moves_the_view_dir_and_rebuilds_symlinks() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let old_dir = discovery_view_dir(&layout);
    assert!(fs::is_dir(&old_dir).unwrap());
    associate_discovery(&ctx, "checkout", DISCOVERY_ID);

    let report = convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap();

    let session_id = SessionId::new(DISCOVERY_ID).unwrap();
    let new_dir = layout.feature_session(&feature_name(), &session_id);
    assert_eq!(report.value.view_dir, new_dir);
    assert!(
        !fs::is_dir(&old_dir).unwrap(),
        "the discovery view dir must move"
    );
    assert!(fs::is_dir(&new_dir).unwrap());

    // Symlinks rebuilt for the target feature: api → feature worktree,
    // web → read-only default worktree.
    let api_target = match fs::read_symlink(&new_dir.join("api")).unwrap() {
        fs::SymlinkTarget::Target(path) => path,
        other => panic!("expected a symlink, got {other:?}"),
    };
    assert!(
        api_target.as_str().contains(".ivar/repos/api/checkout"),
        "api must point at the feature worktree: {api_target}"
    );
    let web_target = match fs::read_symlink(&new_dir.join("web")).unwrap() {
        fs::SymlinkTarget::Target(path) => path,
        other => panic!("expected a symlink, got {other:?}"),
    };
    assert!(
        web_target.as_str().contains(".ivar/repos/web/main"),
        "web must point at the read-only default worktree: {web_target}"
    );

    // The transition marker is gone.
    assert!(!fs::exists(&transition_path(&layout, &feature_name())).unwrap());
    unguard_worktrees(&root);
}
#[test]
fn conversion_from_moved_discovery_cwd_marks_doc_converted() {
    let (_guard, root) = hall_with_discovery_session();
    let layout = Layout::at(root.clone());
    let old_dir = discovery_view_dir(&layout);
    let ctx = Ctx::new(old_dir.clone());
    associate_discovery(&ctx, "checkout", DISCOVERY_ID);

    let report = convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap();
    let doc_path = layout.discovery_doc(&feature_name());
    let doc = crate::store::discovery::parse(&fs::read_text(&doc_path).unwrap().unwrap());
    assert!(
        report.warnings.is_empty(),
        "conversion must not warn after moving cwd"
    );
    assert_eq!(
        doc.frontmatter.status,
        crate::domain::discovery::DiscoveryStatus::Converted
    );
    assert!(!fs::exists(&old_dir).unwrap());
    let new_dir = layout.feature_session(&feature_name(), &SessionId::new(DISCOVERY_ID).unwrap());
    assert_eq!(
        SessionState::read(&new_dir)
            .unwrap()
            .unwrap()
            .feature()
            .unwrap(),
        &feature_name()
    );
    unguard_worktrees(&root);
}

/// Conversion binds the discovery session to the feature, and the rematerialised
/// View Dir gains what a feature session carries: the bootstrap instructions,
/// with no `plans/` or `work` projected.
#[test]
fn convert_writes_bootstrap_instructions_and_projects_no_plans_or_work() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    plan_create::create(
        &ctx,
        PlanCreateInput {
            feature: "checkout".to_owned(),
            artifacts: Vec::new(),
        },
    )
    .unwrap();
    associate_discovery(&ctx, "checkout", DISCOVERY_ID);

    let old_dir = discovery_view_dir(&layout);
    assert_eq!(
        fs::read_symlink(&old_dir.join("plans")).unwrap(),
        fs::SymlinkTarget::Absent,
        "a discovery session carries no plan projection"
    );
    assert_eq!(
        fs::read_symlink(&old_dir.join("work")).unwrap(),
        fs::SymlinkTarget::Absent,
        "a discovery session carries no work projection"
    );
    // The hall has no policy block, so the root file holds all of HALL.md and
    // the view dir adds no instruction file of its own.
    assert_eq!(
        fs::read_text(&old_dir.join("CLAUDE.md")).unwrap(),
        None,
        "a discovery session carries no bootstrap instructions"
    );

    convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap();

    let session_id = SessionId::new(DISCOVERY_ID).unwrap();
    let new_dir = layout.feature_session(&feature_name(), &session_id);
    assert!(
        !fs::exists(&new_dir.join("plans")).unwrap(),
        "the converted view dir must not project plans/"
    );
    assert!(
        !fs::exists(&new_dir.join("work")).unwrap(),
        "the converted view dir must not project work"
    );
    let instructions = fs::read_text(&new_dir.join("CLAUDE.md")).unwrap().unwrap();
    assert!(
        instructions.contains("ivar session — feature `checkout`"),
        "the converted view dir must carry the bootstrap instructions: {instructions}"
    );
    unguard_worktrees(&root);
}

/// Conversion preserves the session id, provider, and original
/// `started_at` — the state file moves with the directory, unchanged
/// except for the binding.
#[test]
fn convert_preserves_session_id_provider_and_started_at() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    discovery_view_dir(&layout);
    associate_discovery(&ctx, "checkout", DISCOVERY_ID);

    let report = convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap();

    assert_eq!(report.value.session_id, DISCOVERY_ID);
    let session_id = SessionId::new(DISCOVERY_ID).unwrap();
    let state = SessionState::read(&layout.feature_session(&feature_name(), &session_id))
        .unwrap()
        .unwrap();
    assert_eq!(state.provider(), Provider::ClaudeCode);
    assert_eq!(state.started_at(), STARTED_AT);
    assert_eq!(state.feature().unwrap().as_str(), "checkout");
    assert!(state.feature_bound_at().is_some());
    unguard_worktrees(&root);
}

/// Conversion is one-way: converting an already-converted session is
/// refused.
#[test]
fn convert_refuses_an_already_converted_session() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    discovery_view_dir(&layout);
    associate_discovery(&ctx, "checkout", DISCOVERY_ID);
    convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap();

    let failure = convert(
        &ctx,
        &ConvertInput {
            session_id: DISCOVERY_ID.to_owned(),
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.convert_already_bound");
    unguard_worktrees(&root);
}

/// Converting a session that is already a feature session (started
/// directly on a feature) is refused the same way.
#[test]
fn convert_refuses_a_feature_session() {
    let (_guard, root) = hall_with_discovery_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    discovery_view_dir(&layout);

    // A feature session: view dir under the feature + bound state.
    let feature_session_id = SessionId::new("3d7f7f2e-3e9b-4c4a-8d3b-7b8f8f0a2c3d").unwrap();
    let feature_dir = layout.feature_session(&feature_name(), &feature_session_id);
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let feature = Feature::read(&layout, &feature_name()).unwrap().unwrap();
    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::ClaudeCode,
        &feature_dir,
    )
    .unwrap();
    let mut state = SessionState::new(Provider::ClaudeCode, STARTED_AT);
    state.bind(feature_name(), STARTED_AT);
    state.write(&feature_dir).unwrap();

    let failure = convert(
        &ctx,
        &ConvertInput {
            session_id: "3d7f7f2e".to_owned(),
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.convert_already_bound");
    unguard_worktrees(&root);
}

#[path = "conversion/owner.rs"]
mod owner;
#[path = "conversion/transition.rs"]
mod transition;
