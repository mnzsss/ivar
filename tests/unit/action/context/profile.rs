//! Unit tests for `crate::action::context::profile`, and the way a session
//! start and a reconnect use it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::action::hall::{self, InitInput};
use crate::action::session::connect::{self, ConnectInput};
use crate::action::session::start::{self, StartInput};
use crate::domain::session::SessionState;
use crate::store::memory::context as snapshots;
use crate::store::memory::db::MemoryDb;
use crate::test_support::hall_root;
use camino::Utf8PathBuf;

fn hall(context: &serde_json::Value, local: Option<&str>) -> (tempfile::TempDir, Utf8PathBuf) {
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
    let path = root.join("ivar.json");
    let mut manifest: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    manifest["context"] = context.clone();
    std::fs::write(&path, manifest.to_string()).unwrap();
    if let Some(local) = local {
        std::fs::write(root.join(".ivar/local.json"), local).unwrap();
    }
    (guard, root)
}

fn skill(root: &Utf8PathBuf, id: &str) {
    let dir = root.join(".ivar/skills").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {id}\ndescription: d\n---\nBody\n"),
    )
    .unwrap();
}

fn resolve_in(root: &Utf8PathBuf, explicit: Option<&str>) -> Result<Resolved, Failure> {
    let layout = Layout::at(root.clone());
    let manifest = crate::store::manifest::Manifest::read(&layout)
        .unwrap()
        .unwrap();
    resolve(&Ctx::new(root.clone()), &layout, &manifest, explicit)
}

fn start_detached(ctx: &Ctx, profile: Option<&str>) -> Result<String, Failure> {
    start::start(
        ctx,
        StartInput {
            feature: None,
            resume: false,
            provider: None,
            detached: true,
            relay: false,
            prompt: None,
            profile: profile.map(str::to_owned),
        },
    )
    .map(|r| r.value.session_id)
}

fn snapshot_hash(root: &Utf8PathBuf, session: &str) -> String {
    let db = MemoryDb::open(Layout::at(root.clone()).memory_db().as_std_path()).unwrap();
    snapshots::load(db.conn(), session)
        .unwrap()
        .unwrap()
        .0
        .profile_hash
}

#[test]
fn a_hall_without_profiles_resolves_to_all_and_the_old_hash() {
    let (_g, root) = hall(&serde_json::json!({}), None);
    let resolved = resolve_in(&root, None).unwrap();
    assert_eq!(resolved.name, "all");
    assert_eq!(resolved.hash, crate::domain::context::content_hash(b"all"));
}

#[test]
fn hall_local_and_explicit_choice_each_win_in_turn_and_origins_are_shown() {
    let context = serde_json::json!({
        "default_profile": "lean",
        "profiles": {
            "lean": {"skills": {"allow": ["a", "b"]}},
            "tiny": {"skills": {"allow": ["a"]}}
        }
    });
    let local =
        r#"{"context":{"default_profile":"tiny","profiles":{"lean":{"skills":{"allow":["a"]}}}}}"#;
    let (_g, root) = hall(&context, Some(local));
    skill(&root, "a");
    skill(&root, "b");

    let by_local = resolve_in(&root, None).unwrap();
    assert_eq!(by_local.name, "tiny");
    let explicit = resolve_in(&root, Some("lean")).unwrap();
    assert_eq!(explicit.name, "lean");
    assert_eq!(explicit.settings()[0].origin, "local:lean");

    // Without the local file the hall's default and origin apply.
    std::fs::remove_file(root.join(".ivar/local.json")).unwrap();
    let hall_only = resolve_in(&root, None).unwrap();
    assert_eq!(hall_only.name, "lean");
    assert_eq!(hall_only.settings()[0].origin, "hall:lean");
}

#[test]
fn the_same_layers_always_resolve_to_the_same_hash() {
    let context = serde_json::json!({"profiles": {"lean": {"skills": {"allow": ["b", "a"]}}}});
    let (_g, root) = hall(&context, None);
    skill(&root, "a");
    skill(&root, "b");
    let first = resolve_in(&root, Some("lean")).unwrap();
    let second = resolve_in(&root, Some("lean")).unwrap();
    assert_eq!(first.hash, second.hash);
}

#[test]
fn what_the_hall_does_not_have_is_reported_before_a_session_exists() {
    let context = serde_json::json!({
        "profiles": {"lean": {
            "skills": {"allow": ["real", "ghost"]},
            "sources": {"deny": ["missing.md"]},
            "mcp": {"nope": {"deny": ["t"]}},
            "ivar_tools": ["graph"]
        }}
    });
    let (_g, root) = hall(&context, None);
    skill(&root, "real");

    let failure = resolve_in(&root, Some("lean")).unwrap_err();
    let details = failure.details.unwrap();
    let mut codes: Vec<&str> = details["problems"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["code"].as_str().unwrap())
        .collect();
    codes.sort_unstable();
    assert_eq!(
        codes,
        [
            "profile.unknown_server",
            "profile.unknown_skill",
            "profile.unknown_source"
        ]
    );
}

#[test]
fn an_invalid_profile_blocks_session_start_and_creates_nothing() {
    let (_g, root) = hall(&serde_json::json!({"profiles": {"lean": {}}}), None);
    let ctx = Ctx::new(root.clone());
    for bad in ["Not A Name", "missing"] {
        let failure = start_detached(&ctx, Some(bad)).unwrap_err();
        assert_eq!(failure.status, crate::error::Status::Blocked, "{bad}");
        assert!(failure.code.starts_with("profile."), "{}", failure.code);
    }
    assert!(!Layout::at(root).discovery_sessions_dir().exists());
}

#[test]
fn a_broken_local_overlay_blocks_session_start() {
    let (_g, root) = hall(
        &serde_json::json!({}),
        Some("{\"context\":{\"profiles\":[]}}"),
    );
    let failure = start_detached(&Ctx::new(root), None).unwrap_err();
    assert_eq!(failure.code, "context.local_overlay_invalid");
}

#[test]
fn the_snapshot_of_a_session_carries_the_resolved_profile_hash() {
    let context = serde_json::json!({"profiles": {"lean": {"ivar_tools": ["memory"]}}});
    let (_g, root) = hall(&context, None);
    let ctx = Ctx::new(root.clone());

    let plain = start_detached(&ctx, None).unwrap();
    assert_eq!(
        snapshot_hash(&root, &plain),
        crate::domain::context::content_hash(b"all")
    );

    let lean = start_detached(&ctx, Some("lean")).unwrap();
    let expected = resolve_in(&root, Some("lean")).unwrap().hash;
    assert_eq!(snapshot_hash(&root, &lean), expected);
    let layout = Layout::at(root);
    let state = crate::action::session::lookup::resolve(&layout, Some(&lean), None)
        .unwrap()
        .state
        .unwrap();
    assert_eq!(state.profile(), Some("lean"));
}

#[test]
fn only_a_reconnect_with_a_profile_switches_it() {
    let context = serde_json::json!({"profiles": {"lean": {"ivar_tools": ["memory"]}}});
    let (_g, root) = hall(&context, None);
    let ctx = Ctx::new(root.clone());
    let id = start_detached(&ctx, None).unwrap();
    let connect_with = |profile: Option<&str>| {
        connect::connect(
            &ctx,
            &ConnectInput {
                session_id: Some(id.clone()),
                feature: None,
                create: false,
                profile: profile.map(str::to_owned),
            },
        )
    };
    let state_of = || -> SessionState {
        let layout = Layout::at(root.clone());
        crate::action::session::lookup::resolve(&layout, Some(&id), None)
            .unwrap()
            .state
            .unwrap()
    };

    // A plain reconnect, even with a different default now declared, keeps it.
    connect_with(None).unwrap();
    assert_eq!(state_of().profile(), None);

    // A bad name leaves the session as it was.
    assert!(connect_with(Some("missing")).is_err());
    assert_eq!(state_of().profile(), None);

    connect_with(Some("lean")).unwrap();
    assert_eq!(state_of().profile(), Some("lean"));
    assert_eq!(
        snapshot_hash(&root, &id),
        resolve_in(&root, Some("lean")).unwrap().hash
    );

    connect_with(Some("all")).unwrap();
    assert_eq!(state_of().profile(), None);
}
