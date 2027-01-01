#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::action::feature::create::{self as feature_create, CreateInput};
use crate::action::feature::promote::{self as feature_promote, PromoteInput};
use crate::action::hall::{self, InitInput};
use crate::action::plan::approve::{self as plan_approve, ApproveInput};
use crate::action::plan::create::{self as plan_create, CreateInput as PlanCreateInput};
use crate::action::session::start::{self as session_start, StartInput};
use crate::domain::feature::Feature;
use crate::domain::name::{BranchName, FeatureName, HallName, RepoName, SessionId};
use crate::domain::provider::{Provider, T3ThreadId};
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::manifest::{Manifest, Providers, Repo};
use crate::test_support::{
    FakeT3, enable_t3_host, fake_t3_command, fake_t3_on_this_thread, git, hall_root, seeded_repo,
};

/// A hall with two registered repos — `api` promoted into `checkout`,
/// `web` left read-only — plus a detached session on `checkout`.
fn hall_with_detached_session() -> (tempfile::TempDir, Utf8PathBuf) {
    hall_with_session(&["api"])
}

/// A hall with `api` and `web` registered, `promoted` promoted into
/// `checkout`, and a detached session on `checkout`.
fn hall_with_session(promoted: &[&str]) -> (tempfile::TempDir, Utf8PathBuf) {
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
    for repo in promoted {
        feature_promote::promote(
            &ctx,
            PromoteInput {
                feature: "checkout".to_owned(),
                repo: (*repo).to_owned(),
                base: None,
            },
        )
        .unwrap();
    }

    session_start::start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: None,
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap();

    (guard, root)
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

fn session_id_of(root: &camino::Utf8Path) -> String {
    let layout = Layout::at(root.to_path_buf());
    let dir = layout
        .feature_dir(&FeatureName::new("checkout").unwrap())
        .join("sessions");
    let entry = fs::read_dir(&dir).unwrap();
    let session_dir = &entry[0];
    session_dir.file_name().unwrap().to_owned()
}

#[test]
fn connect_locates_a_session_by_id_prefix() {
    let (_guard, root) = hall_with_detached_session();
    let ctx = Ctx::new(root.clone());
    let id = session_id_of(&root);

    let report = connect(
        &ctx,
        &ConnectInput {
            session_id: Some(id[..8].to_owned()),
            feature: None,
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap();

    assert!(report.is_clean());
    assert_eq!(report.value.session_id, id);
    assert_eq!(report.value.feature.unwrap().as_str(), "checkout");
    unguard_worktrees(&root);
}

#[test]
fn connect_locates_a_session_by_feature_name() {
    let (_guard, root) = hall_with_detached_session();
    let ctx = Ctx::new(root.clone());
    let id = session_id_of(&root);

    let report = connect(
        &ctx,
        &ConnectInput {
            session_id: None,
            feature: Some("checkout".to_owned()),
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap();

    assert_eq!(report.value.session_id, id);
    unguard_worktrees(&root);
}

/// Connect re-materialises the view dir: a symlink drifted by a stray
/// write (or a promote in another session) is pointed back at the right
/// worktree.
#[test]
fn connect_repairs_drifted_symlinks() {
    let (_guard, root) = hall_with_detached_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let id = session_id_of(&root);
    let session_id = crate::domain::name::SessionId::new(id.clone()).unwrap();
    let view_dir = layout.feature_session(&FeatureName::new("checkout").unwrap(), &session_id);
    let link = view_dir.join("api");
    let wrong = root.join("nowhere");
    fs::replace_symlink(&wrong, &link).unwrap();

    connect(
        &ctx,
        &ConnectInput {
            session_id: Some(id),
            feature: None,
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap();

    assert!(
        fs::is_dir(&link).unwrap(),
        "the drifted api symlink must resolve again"
    );
    let target = match fs::read_symlink(&link).unwrap() {
        fs::SymlinkTarget::Target(path) => path,
        other => panic!("expected a symlink, got {other:?}"),
    };
    assert!(
        target.as_str().contains(".ivar/repos/api/checkout"),
        "the symlink must point back at the feature worktree: {target}"
    );
    unguard_worktrees(&root);
}

/// Connect re-applies the read-only guard on non-promoted worktrees — the
/// stale state a crashed guard-lift leaves behind.
#[test]
fn connect_repairs_read_only_guards_on_non_promoted_worktrees() {
    let (_guard, root) = hall_with_detached_session();
    let ctx = Ctx::new(root.clone());
    let web_worktree = root.join(".ivar/repos/web/main");

    // The guard materialisation applied...
    assert_eq!(
        fs::unix_mode(&web_worktree).unwrap().unwrap() & 0o222,
        0,
        "the non-promoted worktree starts read-only-guarded"
    );
    // ...drifts: a crashed lift leaves the write bits back.
    fs::restore_write_bits(&web_worktree).unwrap();
    let id = session_id_of(&root);

    connect(
        &ctx,
        &ConnectInput {
            session_id: Some(id),
            feature: None,
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap();

    assert_eq!(
        fs::unix_mode(&web_worktree).unwrap().unwrap() & 0o222,
        0,
        "connect must re-apply the read-only guard"
    );
    unguard_worktrees(&root);
}

/// Idempotent: connecting to an already-correct view dir must not rename
/// any symlink (each rename opens a transient resolution race — see
/// `infra::fs`). An unchanged link keeps its inode.
#[test]
fn connect_on_an_unchanged_view_dir_is_a_no_op() {
    use std::os::unix::fs::MetadataExt;

    let (_guard, root) = hall_with_detached_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let id = session_id_of(&root);
    let session_id = crate::domain::name::SessionId::new(id.clone()).unwrap();
    let view_dir = layout.feature_session(&FeatureName::new("checkout").unwrap(), &session_id);
    let link = view_dir.join("api");
    let inode_before = fs_err::symlink_metadata(link.as_std_path()).unwrap().ino();

    connect(
        &ctx,
        &ConnectInput {
            session_id: Some(id),
            feature: None,
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap();

    let inode_after = fs_err::symlink_metadata(link.as_std_path()).unwrap().ino();
    assert_eq!(
        inode_before, inode_after,
        "an unchanged symlink must not be replaced"
    );
    unguard_worktrees(&root);
}

/// The binding connect emits — the `IVAR_*` env-var contract.
#[test]
fn connect_emits_the_session_binding_env_vars() {
    let (_guard, root) = hall_with_detached_session();
    let ctx = Ctx::new(root.clone());
    let id = session_id_of(&root);

    let report = connect(
        &ctx,
        &ConnectInput {
            session_id: Some(id.clone()),
            feature: None,
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap();
    let outcome = &report.value;

    let mut out = Vec::new();
    outcome.write_human(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains(&format!("export IVAR_SESSION_ID={id}")),
        "was: {text}"
    );
    assert!(text.contains("export IVAR_FEATURE=checkout"), "was: {text}");
    assert!(
        text.contains(&format!("export IVAR_SESSION_PATH={}", outcome.view_dir)),
        "was: {text}"
    );
    unguard_worktrees(&root);
}

/// A discovery session (no feature bound) connects too — the feature env
/// var is simply absent.
#[test]
fn connect_resolves_a_discovery_session() {
    let (_guard, root) = hall_root();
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
    let origins = root.parent().unwrap().join("origins");
    let api_origin = seeded_repo(&origins.join("api"), "main");
    let layout = Layout::at(root.clone());
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![Repo::new(
            RepoName::new("api").unwrap(),
            api_origin.as_str(),
            BranchName::new("main").unwrap(),
        )],
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    // Materialise a discovery session directly rather than through
    // `session start`: connect only cares about the shape on disk.
    let session_id =
        crate::domain::name::SessionId::new("2c6e6f1e-2d8a-4b3a-9c2a-6a7f6f9a1b2c".to_owned())
            .unwrap();
    let view_dir = layout.discovery_session(&session_id);
    crate::action::session::view::materialise(
        &layout,
        &manifest,
        None,
        Provider::ClaudeCode,
        &view_dir,
    )
    .unwrap();
    let state = crate::domain::session::SessionState::new(
        Provider::ClaudeCode,
        "2026-01-01T00:00:00.000000000Z",
    );
    state.write(&view_dir).unwrap();

    let report = connect(
        &ctx,
        &ConnectInput {
            session_id: Some("2c6e6f1e".to_owned()),
            feature: None,
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap();

    assert_eq!(report.value.feature, None);
    assert_eq!(report.value.session_id, session_id.to_string());
    assert!(fs::is_dir(&report.value.view_dir.join("api")).unwrap());
    unguard_worktrees(&root);
}

#[test]
fn connect_with_no_filter_is_blocked() {
    let (_guard, root) = hall_with_detached_session();
    let ctx = Ctx::new(root.clone());

    let failure = connect(
        &ctx,
        &ConnectInput {
            session_id: None,
            feature: None,
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.lookup_needs_filter");
    unguard_worktrees(&root);
}

/// Connect re-materialises the whole view dir, so a session whose entries were
/// deleted behind ivar's back is repaired: the provider's commands symlink and
/// the session instruction file all come back, with no `plans/` or `work`
/// projected.
#[test]
fn connect_repairs_commands_and_instructions() {
    let (_guard, root) = hall_with_detached_session();
    let ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());

    // Scaffold the plan so the feature dir has working documents.
    plan_create::create(
        &ctx,
        PlanCreateInput {
            feature: "checkout".to_owned(),
            artifacts: Vec::new(),
        },
    )
    .unwrap();
    let id = session_id_of(&root);
    let session_id = crate::domain::name::SessionId::new(id.clone()).unwrap();
    let view_dir = layout.feature_session(&FeatureName::new("checkout").unwrap(), &session_id);

    // Drift: the commands symlink and the session instruction file disappear.
    fs::remove_file(&view_dir.join(".claude/commands")).unwrap();
    fs::remove_file(&view_dir.join("CLAUDE.md")).unwrap();
    assert!(!fs::exists(&view_dir.join("CLAUDE.md")).unwrap());

    connect(
        &ctx,
        &ConnectInput {
            session_id: Some(id),
            feature: None,
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap();

    // No plans/ projection or work symlink in the view dir.
    assert!(
        !fs::exists(&view_dir.join("plans")).unwrap(),
        "view dir must not project plans/"
    );
    assert!(
        !fs::exists(&view_dir.join("work")).unwrap(),
        "view dir must not project work"
    );
    // The provider's commands reach the agent again.
    assert!(
        fs::is_file(&view_dir.join(".claude/commands/ivar-review.md")).unwrap(),
        "connect must restore the provider's commands symlink"
    );
    // The session instruction file is back, with the bootstrap block.
    let instructions = fs::read_text(&view_dir.join("CLAUDE.md")).unwrap().unwrap();
    assert!(
        instructions.contains("ivar session — feature `checkout`"),
        "connect must restore the bootstrap instructions: {instructions}"
    );
    unguard_worktrees(&root);
}

#[test]
fn connect_with_an_unknown_session_is_blocked() {
    let (_guard, root) = hall_with_detached_session();
    let ctx = Ctx::new(root.clone());

    let failure = connect(
        &ctx,
        &ConnectInput {
            session_id: Some("deadbeef".to_owned()),
            feature: None,
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.not_found");
    unguard_worktrees(&root);
}

#[test]
fn connect_with_an_ambiguous_prefix_is_blocked() {
    let (_guard, root) = hall_with_detached_session();
    let ctx = Ctx::new(root.clone());
    // A second session under the same feature makes the feature-name
    // lookup ambiguous.
    session_start::start(
        &ctx,
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: None,
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap();

    let failure = connect(
        &ctx,
        &ConnectInput {
            session_id: None,
            feature: Some("checkout".to_owned()),
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.ambiguous");
    unguard_worktrees(&root);
}

/// The bug this fixes: a `--feature` search only looks under
/// `.ivar/features/<f>/sessions/`, so a discovery session already holding that
/// feature's work is invisible to it. Reporting only `session.start_first`
/// sent agents off to open a second session beside the one with the work; the
/// failure must name the candidates and point at `session convert`.
#[test]
fn connect_by_feature_names_discovery_sessions_as_convert_candidates() {
    let (_guard, root) = hall_with_detached_session();
    let ctx = Ctx::new(root.clone());
    // A discovery session: no feature, so it lands under `.ivar/sessions/`.
    let discovery = session_start::start(
        &ctx,
        StartInput {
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
    .session_id;
    // A feature with no session of its own is the case that used to dead-end.
    feature_create::create(
        &ctx,
        CreateInput {
            name: "billing".to_owned(),
            branch: None,
            base: None,
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();

    let failure = connect(
        &ctx,
        &ConnectInput {
            session_id: None,
            feature: Some("billing".to_owned()),
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap_err();

    assert_eq!(failure.code, "session.not_found");
    let actual = failure
        .actual
        .clone()
        .expect("the failure names what it found");
    assert!(
        actual.contains(&discovery),
        "the discovery session must be named as a candidate: {actual}"
    );
    assert!(
        failure
            .fix_actions
            .iter()
            .any(|fix| fix.code == "session.convert"),
        "convert must be offered before start: {:?}",
        failure.fix_actions
    );
    unguard_worktrees(&root);
}

/// What `/ivar-connect <feature>` relies on: a feature with no session gets
/// one, and a second call attaches to that same session rather than opening
/// another.
#[test]
fn connect_with_create_starts_a_session_then_reattaches_to_it() {
    let (_guard, root) = hall_with_detached_session();
    let ctx = Ctx::new(root.clone());

    let created = connect(
        &ctx,
        &ConnectInput {
            session_id: None,
            feature: Some("checkout".to_owned()),
            create: true,
            profile: None,
            no_open: false,
        },
    )
    .unwrap()
    .value;
    assert_eq!(
        created.feature.as_ref().map(ToString::to_string).as_deref(),
        Some("checkout")
    );

    // Nothing is running in it, so it is free — the second call must reuse it.
    let again = connect(
        &ctx,
        &ConnectInput {
            session_id: None,
            feature: Some("checkout".to_owned()),
            create: true,
            profile: None,
            no_open: false,
        },
    )
    .unwrap()
    .value;
    assert_eq!(
        again.session_id, created.session_id,
        "a free session must be reused, never duplicated"
    );
    unguard_worktrees(&root);
}

#[test]
fn omp_session_reconnect_repairs_deleted_projections() {
    let (_guard, root) = hall_with_detached_session();
    let _ctx = Ctx::new(root.clone());
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    let session_id = SessionId::new(uuid::Uuid::new_v4().to_string()).unwrap();
    let view_dir = layout.feature_session(&FeatureName::new("checkout").unwrap(), &session_id);

    let hall_omp_commands = layout.commands_dir(&Provider::Omp);
    crate::harness::commands::materialise(&hall_omp_commands).unwrap();

    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::Omp,
        &view_dir,
    )
    .unwrap();

    let commands_link = view_dir.join(".omp/commands");
    assert_eq!(
        crate::infra::fs::read_symlink(&commands_link).unwrap(),
        crate::infra::fs::SymlinkTarget::Target(hall_omp_commands.clone()),
    );

    // Simulate drift: delete the projected symlink
    crate::infra::fs::remove_path(&commands_link).unwrap();
    assert_eq!(
        crate::infra::fs::read_symlink(&commands_link).unwrap(),
        crate::infra::fs::SymlinkTarget::Absent,
    );

    // Reconnect/re-materialise view dir
    crate::action::session::view::materialise(
        &layout,
        &manifest,
        Some(&feature),
        Provider::Omp,
        &view_dir,
    )
    .unwrap();

    // Projections must be repaired
    assert_eq!(
        crate::infra::fs::read_symlink(&commands_link).unwrap(),
        crate::infra::fs::SymlinkTarget::Target(hall_omp_commands),
        "reconnect must restore a deleted projection"
    );
}

fn write_plan(root: &Utf8PathBuf, frontmatter: &str, approve: bool) {
    let layout = Layout::at(root.clone());
    let feature = FeatureName::new("checkout").unwrap();
    fs::ensure_dir(&layout.plan_dir(&feature)).unwrap();
    fs::write_text(
        &layout.plan_dir(&feature).join("plan.md"),
        &format!("---\n{frontmatter}\n---\n# Plan\n"),
    )
    .unwrap();
    if approve {
        plan_approve::approve(
            &Ctx::new(root.clone()),
            ApproveInput {
                feature: "checkout".to_owned(),
                gate: "plan".to_owned(),
            },
        )
        .unwrap();
    }
}

fn connect_to_checkout(root: &Utf8PathBuf) -> Report<ConnectOutcome> {
    connect(
        &Ctx::new(root.clone()),
        &ConnectInput {
            session_id: None,
            feature: Some("checkout".to_owned()),
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap()
}

#[test]
fn connect_promotes_the_repos_an_approved_plan_declares() {
    let (_guard, root) = hall_with_session(&["api"]);
    write_plan(&root, "repos: [api, web]", true);

    let report = connect_to_checkout(&root);

    assert_eq!(report.value.promoted, vec![RepoName::new("web").unwrap()]);
    let layout = Layout::at(root.clone());
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    assert!(feature.is_promoted(&RepoName::new("web").unwrap()));
    let link = report.value.view_dir.join("web");
    let target = match fs::read_symlink(&link).unwrap() {
        fs::SymlinkTarget::Target(path) => path,
        other => panic!("expected a symlink, got {other:?}"),
    };
    assert!(
        target.as_str().contains(".ivar/repos/web/checkout"),
        "web must be linked to its feature worktree: {target}"
    );
    unguard_worktrees(&root);
}

#[test]
fn connect_with_create_also_promotes_the_declared_repos() {
    let (_guard, root) = hall_with_session(&[]);
    write_plan(&root, "repos: [web]", true);

    let report = connect(
        &Ctx::new(root.clone()),
        &ConnectInput {
            session_id: None,
            feature: Some("checkout".to_owned()),
            create: true,
            profile: None,
            no_open: false,
        },
    )
    .unwrap();

    assert_eq!(report.value.promoted, vec![RepoName::new("web").unwrap()]);
    unguard_worktrees(&root);
}

#[test]
fn connect_never_promotes_from_an_unapproved_plan() {
    let (_guard, root) = hall_with_session(&["api"]);
    write_plan(&root, "repos: [api, web]", false);

    let report = connect_to_checkout(&root);

    assert!(report.value.promoted.is_empty());
    let layout = Layout::at(root.clone());
    let feature = Feature::read(&layout, &FeatureName::new("checkout").unwrap())
        .unwrap()
        .unwrap();
    assert!(!feature.is_promoted(&RepoName::new("web").unwrap()));
    unguard_worktrees(&root);
}

#[test]
fn connect_warns_when_an_approved_legacy_plan_leaves_nothing_promoted() {
    let (_guard, root) = hall_with_session(&[]);
    write_plan(&root, "owner: platform", true);

    let report = connect_to_checkout(&root);

    assert!(report.value.promoted.is_empty());
    let warning = report
        .warnings
        .iter()
        .find(|warning| warning.code == "connect.no_repos_declared")
        .expect("a legacy plan with nothing promoted must warn");
    assert!(
        warning.what.contains("ivar feature promote"),
        "{}",
        warning.what
    );
    unguard_worktrees(&root);
}

#[test]
fn connect_stays_quiet_for_a_legacy_plan_once_a_repo_is_promoted() {
    let (_guard, root) = hall_with_session(&["api"]);
    write_plan(&root, "owner: platform", true);

    let report = connect_to_checkout(&root);

    assert!(
        report
            .warnings
            .iter()
            .all(|warning| warning.code != "connect.no_repos_declared")
    );
    unguard_worktrees(&root);
}

/// Callers `eval` connect's stdout, so a promotion report may only ride along
/// as a comment: a human sees it, the shell executes nothing but the exports.
#[test]
fn connect_reports_what_it_promoted_without_adding_an_executable_line() {
    let (_guard, root) = hall_with_session(&["api"]);
    write_plan(&root, "repos: [api, web]", true);

    let report = connect_to_checkout(&root);

    let mut out = Vec::new();
    report.value.write_human(&mut out).unwrap();
    let text = String::from_utf8(out).unwrap();

    assert!(text.contains("promoted web"), "was: {text}");
    assert!(
        text.lines()
            .all(|line| line.starts_with('#') || line.starts_with("export ")),
        "was: {text}"
    );
}

// -- base view -------------------------------------------------------------

/// A hall whose `api` origin has `main` plus a `develop` carrying
/// `DEVELOP.md`, synced, with an unpromoted feature `release` whose
/// declared base is `base`. No session yet.
fn hall_with_based_feature(base: &str) -> (tempfile::TempDir, Utf8PathBuf) {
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

    let origin = seeded_repo(&root.parent().unwrap().join("origins").join("api"), "main");
    git(&origin, &["checkout", "-b", "develop"]);
    std::fs::write(origin.join("DEVELOP.md"), "develop\n").unwrap();
    git(&origin, &["add", "DEVELOP.md"]);
    git(&origin, &["commit", "-m", "develop"]);
    git(&origin, &["checkout", "main"]);

    let layout = Layout::at(root.clone());
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(vec![Provider::ClaudeCode], Provider::ClaudeCode),
        vec![Repo::new(
            RepoName::new("api").unwrap(),
            origin.as_str(),
            BranchName::new("main").unwrap(),
        )],
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();

    feature_create::create(
        &ctx,
        CreateInput {
            name: "release".to_owned(),
            branch: None,
            base: Some(base.to_owned()),
            parent: None,
            via: None,
            strategy: None,
        },
    )
    .unwrap();
    crate::action::sync::sync(&ctx, &Default::default()).unwrap();

    (guard, root)
}

fn connect_create_release(ctx: &Ctx) -> Report<ConnectOutcome> {
    connect(
        ctx,
        &ConnectInput {
            session_id: None,
            feature: Some("release".to_owned()),
            create: true,
            profile: None,
            no_open: false,
        },
    )
    .unwrap()
}

/// R-BASE-FRESH: reconnecting picks up what the origin's base branch
/// gained since the session started.
#[test]
fn connect_fast_forwards_the_base_worktree_to_the_origin() {
    let (_guard, root) = hall_with_based_feature("develop");
    let ctx = Ctx::new(root.clone());
    let first = connect_create_release(&ctx);
    let develop = root.join(".ivar/repos/api/develop");
    assert!(
        fs::is_dir(&develop).unwrap(),
        "the first connect cuts the base worktree"
    );

    // The origin's develop gains a commit after the session started.
    let origin = root.parent().unwrap().join("origins").join("api");
    git(&origin, &["checkout", "develop"]);
    std::fs::write(origin.join("NEXT.md"), "next\n").unwrap();
    git(&origin, &["add", "NEXT.md"]);
    git(&origin, &["commit", "-m", "next"]);
    git(&origin, &["checkout", "main"]);

    let again = connect_create_release(&ctx);

    assert_eq!(again.value.session_id, first.value.session_id);
    assert!(again.is_clean(), "warnings: {:?}", again.warnings);
    assert_eq!(
        std::fs::read_to_string(develop.join("NEXT.md")).unwrap(),
        "next\n",
        "connect must fast-forward the base worktree"
    );
    assert_eq!(
        fs::unix_mode(&develop).unwrap().unwrap() & 0o222,
        0,
        "the refreshed base worktree is guarded read-only again"
    );
    unguard_worktrees(&root);
}

/// `connect --create` runs `session start` and then its own preparation;
/// the absent base is reported once, not twice.
#[test]
fn connect_with_create_reports_an_absent_base_once() {
    let (_guard, root) = hall_with_based_feature("nope");
    let ctx = Ctx::new(root.clone());

    let report = connect_create_release(&ctx);

    let absent = report
        .warnings
        .iter()
        .filter(|warning| warning.code == "session.base_absent" && warning.subject == "api")
        .count();
    assert_eq!(absent, 1, "warnings: {:?}", report.warnings);
    unguard_worktrees(&root);
}

fn detached_t3_session(root: &Utf8PathBuf) -> String {
    let started = session_start::start(
        &Ctx::new(root.clone()),
        StartInput {
            feature: Some("checkout".to_owned()),
            resume: false,
            provider: Some("t3".to_owned()),
            detached: true,
            relay: false,
            prompt: None,
            profile: None,
            capture: false,
        },
    )
    .unwrap();
    started.value.session_id
}

#[test]
fn connecting_to_a_t3_session_starts_a_new_thread_in_the_hall_project() {
    let (_guard, root) = hall_with_detached_session();
    enable_t3_host(&root, Provider::ClaudeCode);
    let session_id = detached_t3_session(&root);
    let fake = FakeT3::install(&root);
    let _t3 = fake_t3_on_this_thread(&fake);
    let input = ConnectInput {
        session_id: Some(session_id),
        feature: None,
        create: false,
        profile: None,
        no_open: false,
    };

    let first = connect(&Ctx::new(root.clone()), &input).unwrap().value;
    connect(&Ctx::new(root), &input).unwrap();
    let hall = first.view_dir.ancestors().nth(5).unwrap();

    assert_eq!(fake.projects(), vec![hall.to_string()]);
    assert_eq!(fake.log().matches(&format!("app {hall}\n")).count(), 2);
    assert_eq!(
        fake.log()
            .matches(&format!("thread start {hall} --title checkout\n"))
            .count(),
        2
    );
}

#[test]
fn connect_create_never_opens_t3_even_when_t3_is_the_default_provider() {
    let (_guard, root) = hall_with_detached_session();
    enable_t3_host(&root, Provider::T3);
    detached_t3_session(&root);
    let fake = FakeT3::install(&root);
    let _t3 = fake_t3_on_this_thread(&fake);

    connect(
        &Ctx::new(root),
        &ConnectInput {
            session_id: None,
            feature: Some("checkout".to_owned()),
            create: true,
            profile: None,
            no_open: false,
        },
    )
    .unwrap();

    assert_eq!(fake.log(), "");
}

#[test]
fn a_failing_reopen_is_a_warning_and_leaves_the_binding_intact() {
    let (_guard, root) = hall_with_detached_session();
    enable_t3_host(&root, Provider::ClaudeCode);
    let session_id = detached_t3_session(&root);
    let fake = FakeT3::install(&root);
    let _t3 = crate::test_support::redirect_t3(fake_t3_command(&fake).env("T3_FAKE_FAIL", "1"));

    let report = connect(
        &Ctx::new(root),
        &ConnectInput {
            session_id: Some(session_id.clone()),
            feature: None,
            create: false,
            profile: None,
            no_open: false,
        },
    )
    .unwrap();

    assert_eq!(report.value.session_id, session_id);
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.code == "session.t3_open_failed")
    );
}

/// Connect to a fresh `t3` session from `thread`, returning the report and
/// what `t3` was asked to do.
fn connect_t3(thread: Option<&str>, no_open: bool) -> (Report<ConnectOutcome>, String) {
    let (_guard, root) = hall_with_detached_session();
    enable_t3_host(&root, Provider::ClaudeCode);
    let session_id = detached_t3_session(&root);
    let fake = FakeT3::install(&root);
    let _t3 = fake_t3_on_this_thread(&fake);
    let ctx = Ctx::new(root.clone()).with_t3_thread(thread.map(|id| T3ThreadId::new(id).unwrap()));

    let report = connect(
        &ctx,
        &ConnectInput {
            session_id: Some(session_id.clone()),
            feature: None,
            create: false,
            profile: None,
            no_open,
        },
    )
    .unwrap();

    assert_eq!(report.value.session_id, session_id);
    unguard_worktrees(&root);
    (report, fake.log())
}

#[test]
fn connecting_from_a_t3_thread_opens_no_thread_and_says_how_to() {
    let (report, log) = connect_t3(Some("a"), false);

    assert_eq!(log, "");
    let skipped = report
        .warnings
        .iter()
        .find(|warning| warning.code == "session.t3_open_skipped")
        .expect("the skip is reported");
    assert!(
        skipped.what.contains("thread start --title 'checkout'"),
        "{}",
        skipped.what
    );
}

#[test]
fn connect_with_no_open_opens_no_thread_and_says_nothing() {
    for thread in [None, Some("a")] {
        let (report, log) = connect_t3(thread, true);

        assert_eq!(log, "");
        assert!(
            !report
                .warnings
                .iter()
                .any(|warning| warning.code.starts_with("session.t3_")),
            "{:?}",
            report.warnings
        );
    }
}
