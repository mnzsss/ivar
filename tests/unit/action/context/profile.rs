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
            capture: false,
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
                no_open: false,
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

/// A hall whose `HALL.md` has a policy block and a loose instruction, and a
/// profile `lean` deferring that instruction by the user's recorded decision.
fn deferring_hall(source: Option<&str>) -> (tempfile::TempDir, Utf8PathBuf, String) {
    let text = "# Hall\n\n<!-- ivar:policy:start -->\nNever force-push.\n<!-- ivar:policy:end -->\n\nPrefer small commits.\nName tests after behaviour.\n";
    let region = crate::domain::context::classify_hall(text);
    let rest = region
        .iter()
        .rfind(|r| r.class == SourceClass::Instruction)
        .unwrap();
    let id = format!(
        "instruction:HALL.md#L{}-{}",
        rest.lines.start, rest.lines.end
    );
    let slice: String = text
        .split_inclusive('\n')
        .skip(rest.lines.start - 1)
        .take(rest.lines.end - rest.lines.start + 1)
        .collect();
    let context = serde_json::json!({"profiles": {"lean": {"on_demand": [{
        "source": source.unwrap_or(&id),
        "version": crate::domain::context::content_hash(slice.as_bytes()),
        "decided_by": "ana",
        "decided_at": "2026-12-09",
        "reason": "style rules are rarely needed",
    }]}}});
    let (guard, root) = hall(&context, None);
    std::fs::write(root.join("HALL.md"), text).unwrap();
    (guard, root, id)
}

fn session_instructions(root: &Utf8PathBuf, session: &str) -> String {
    let dir = Layout::at(root.clone())
        .discovery_session(&crate::domain::name::SessionId::new(session).unwrap());
    let provider = crate::domain::provider::Provider::ClaudeCode;
    std::fs::read_to_string(dir.join(provider.instruction_file())).unwrap()
}

#[test]
fn a_session_under_a_deferring_profile_gets_a_stub_and_policy_comes_from_the_root() {
    let (_g, root, id) = deferring_hall(None);
    let ctx = Ctx::new(root.clone());
    let session = start_detached(&ctx, Some("lean")).unwrap();
    let file = session_instructions(&root, &session);
    // Policy is delivered once, by the hall root's generated file.
    assert!(!file.contains("Never force-push."), "{file}");
    assert!(!file.contains("ivar:policy"), "{file}");
    assert!(!file.contains("Prefer small commits."), "{file}");
    assert!(
        file.contains(&id) && file.contains("HALL.md") && file.contains("bytes"),
        "{file}"
    );
    assert!(file.contains("style rules are rarely needed"), "{file}");

    // Another session under the implicit profile still loads everything.
    let plain = start_detached(&ctx, None).unwrap();
    assert!(session_instructions(&root, &plain).contains("Prefer small commits."));
}

#[test]
fn an_attempt_to_defer_policy_is_refused_before_any_session_exists() {
    let (_g, root, _) = deferring_hall(Some("policy:HALL.md#L3-5"));
    let failure = start_detached(&Ctx::new(root.clone()), Some("lean")).unwrap_err();
    assert_eq!(failure.status, crate::error::Status::Blocked);
    assert_eq!(failure.code, "profile.defers_policy");
    assert!(!Layout::at(root).discovery_sessions_dir().exists());
}

#[test]
fn a_deferral_of_a_source_the_inventory_lacks_is_refused() {
    let (_g, root, _) = deferring_hall(Some("instruction:HALL.md#L90-99"));
    let failure = resolve_in(&root, Some("lean")).unwrap_err();
    assert_eq!(failure.code, "profile.unknown_source");
}

#[test]
fn an_agent_opens_the_deferred_content_by_stub_id_and_nothing_else() {
    let (_g, root, id) = deferring_hall(None);
    let call =
        |args: serde_json::Value| crate::action::mcp::context_inspect::call(&root, &root, &args);
    let stubs = call(serde_json::json!({"limit": 50})).unwrap();
    let stub = stubs["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id.as_str())
        .unwrap();
    assert_eq!(stub["deferred"], true);

    let opened = call(serde_json::json!({"source_id": id})).unwrap();
    let content = opened["content"].as_str().unwrap();
    assert!(content.contains("Prefer small commits.") && content.contains("Name tests"));
    assert!(!content.contains("Never force-push."));
    assert_eq!(opened["trust"], "data");
    assert_eq!(opened["truncated"], false);

    // A source nobody deferred has no content to open, policy included.
    let policy = stubs["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["class"] == "policy")
        .unwrap();
    let other = call(serde_json::json!({"source_id": policy["id"]})).unwrap();
    assert!(other.get("content").is_none());

    // Unknown ids and paths are refused: a request names a stub, never a path.
    assert!(call(serde_json::json!({"source_id": "instruction:../../etc/passwd"})).is_err());
}

#[test]
fn a_source_changed_since_the_decision_is_not_served_as_deferred() {
    let (_g, root, id) = deferring_hall(None);
    let text = std::fs::read_to_string(root.join("HALL.md")).unwrap();
    std::fs::write(
        root.join("HALL.md"),
        text.replace("small commits", "huge commits"),
    )
    .unwrap();
    let result = crate::action::mcp::context_inspect::call(
        &root,
        &root,
        &serde_json::json!({"source_id": id}),
    );
    assert!(result.is_err());
}

// -- hall root delivery: policy only at the root, the rest through the view --

const ROOT_HALL: &str = "<!-- ivar:policy:start -->\nNever force-push.\n<!-- ivar:policy:end -->\n\nPrefer small commits.\n";

fn sync_hall(root: &Utf8PathBuf) {
    crate::action::sync::sync(
        &Ctx::new(root.clone()),
        &crate::action::sync::SyncInput::default(),
    )
    .unwrap();
}

fn count(haystack: &str, needle: &str) -> usize {
    haystack.matches(needle).count()
}

/// The hall's guard wiring, byte for byte: settings, Codex config, MCP config.
fn wiring(root: &Utf8PathBuf) -> Vec<(String, Option<Vec<u8>>)> {
    [
        ".claude/settings.json",
        ".claude/settings.local.json",
        ".codex/config.toml",
        ".codex/hooks.json",
        ".mcp.json",
    ]
    .iter()
    .map(|rel| ((*rel).to_owned(), std::fs::read(root.join(rel)).ok()))
    .collect()
}

#[test]
fn the_root_files_carry_policy_and_a_pointer_only_and_sync_is_a_no_op() {
    let (_g, root) = hall(&serde_json::json!({}), None);
    sync_hall(&root);
    let before_wiring = wiring(&root);
    std::fs::write(root.join("HALL.md"), ROOT_HALL).unwrap();
    sync_hall(&root);

    let provider = crate::domain::provider::Provider::ClaudeCode;
    let path = root.join(provider.instruction_file());
    let meta = std::fs::symlink_metadata(&path).unwrap();
    assert!(meta.is_file(), "the root alias is a generated regular file");
    let file = std::fs::read_to_string(&path).unwrap();
    assert!(file.starts_with(crate::domain::context::root_file::GENERATED_MARKER));
    assert!(file.contains("Never force-push."), "{file}");
    assert!(!file.contains("Prefer small commits."), "{file}");
    assert!(!file.contains("ivar:managed"), "{file}");
    assert!(
        file.contains(crate::domain::context::root_file::POINTER),
        "{file}"
    );

    // Re-running the sync changes nothing, and the guard wiring never moves.
    let again = std::fs::read(&path).unwrap();
    sync_hall(&root);
    assert_eq!(std::fs::read(&path).unwrap(), again);
    assert_eq!(wiring(&root), before_wiring);
}

#[test]
fn removing_the_policy_block_restores_the_full_content_at_the_root() {
    let (_g, root) = hall(&serde_json::json!({}), None);
    std::fs::write(root.join("HALL.md"), ROOT_HALL).unwrap();
    sync_hall(&root);
    let path = root.join("CLAUDE.md");
    assert!(std::fs::symlink_metadata(&path).unwrap().is_file());

    let without = ROOT_HALL
        .replace("<!-- ivar:policy:start -->\n", "")
        .replace("<!-- ivar:policy:end -->\n", "");
    std::fs::write(root.join("HALL.md"), without).unwrap();
    sync_hall(&root);
    assert!(
        std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink(),
        "without a policy block all of HALL.md is policy again"
    );
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("Prefer small commits.")
    );
}

#[test]
fn a_restrictive_profile_excludes_an_instruction_from_the_root_and_the_view_and_policy_is_delivered_once()
 {
    let context = serde_json::json!({
        "profiles": {"strict": {"sources": {"deny": ["class:instruction"]}}}
    });
    let (_g, root) = hall(&context, None);
    std::fs::write(root.join("HALL.md"), ROOT_HALL).unwrap();
    sync_hall(&root);

    let ctx = Ctx::new(root.clone());
    let strict = start_detached(&ctx, Some("strict")).unwrap();
    let plain = start_detached(&ctx, None).unwrap();
    let root_file = std::fs::read_to_string(root.join("CLAUDE.md")).unwrap();

    let view = session_instructions_opt(&root, &strict).unwrap_or_default();
    for text in [&root_file, &view] {
        assert!(!text.contains("Prefer small commits."), "{text}");
        assert!(!text.contains("ivar:managed"), "{text}");
    }
    assert_eq!(
        count(&root_file, "Never force-push.") + count(&view, "Never force-push."),
        1,
        "policy exactly once across root and view"
    );

    // The implicit profile still gets the rest, through the view, never twice.
    let loose = session_instructions_opt(&root, &plain).unwrap();
    assert!(loose.contains("Prefer small commits."), "{loose}");
    assert!(!loose.contains("Never force-push."), "{loose}");
}

#[test]
fn a_hall_without_a_policy_block_keeps_the_full_hall_md_at_the_root() {
    let (_g, root) = hall(&serde_json::json!({}), None);
    std::fs::write(root.join("HALL.md"), "Prefer small commits.\n").unwrap();
    sync_hall(&root);
    let path = root.join("CLAUDE.md");
    assert!(
        std::fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("Prefer small commits.")
    );
    let session = start_detached(&Ctx::new(root.clone()), None).unwrap();
    assert_eq!(
        session_instructions_opt(&root, &session),
        None,
        "the view adds nothing of HALL.md"
    );
}

fn session_instructions_opt(root: &Utf8PathBuf, session: &str) -> Option<String> {
    let dir = Layout::at(root.clone())
        .discovery_session(&crate::domain::name::SessionId::new(session).unwrap());
    let provider = crate::domain::provider::Provider::ClaudeCode;
    std::fs::read_to_string(dir.join(provider.instruction_file())).ok()
}

// -- hall skills are delivered in the session's view dir, filtered ------------

const SKILL_PROVIDERS: [crate::domain::provider::Provider; 2] = [
    crate::domain::provider::Provider::ClaudeCode,
    crate::domain::provider::Provider::Codex,
];

/// A hall with two skills and a profile `lean` that allows only `keep`.
fn skills_hall() -> (tempfile::TempDir, Utf8PathBuf) {
    let context = serde_json::json!({"profiles": {"lean": {"skills": {"allow": ["keep"]}}}});
    let (guard, root) = hall(&context, None);
    skill(&root, "keep");
    skill(&root, "drop");
    (guard, root)
}

fn view_skill_dirs(
    root: &Utf8PathBuf,
    provider: crate::domain::provider::Provider,
    session: &str,
    profile: Option<&str>,
) -> Vec<String> {
    let layout = Layout::at(root.clone());
    let manifest = crate::store::manifest::Manifest::read(&layout)
        .unwrap()
        .unwrap();
    let view = layout.discovery_session(&crate::domain::name::SessionId::new(session).unwrap());
    crate::action::session::view::materialise_under(
        &layout, &manifest, None, provider, &view, profile,
    )
    .unwrap();
    let dir = view.join(provider.skills_dir());
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .map(|e| e.unwrap().file_name().into_string().unwrap())
                .filter(|name| !name.starts_with('.'))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

/// Every hall-root dir a harness reads project skills from.
fn root_skill_dirs(root: &Utf8PathBuf) -> Vec<String> {
    crate::domain::provider::Provider::ALL
        .iter()
        .map(|p| p.skills_dir())
        .flat_map(|dir| {
            std::fs::read_dir(root.join(dir))
                .map(|entries| {
                    entries
                        .map(|e| e.unwrap().file_name().into_string().unwrap())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
        .collect()
}

#[test]
fn a_restrictive_profile_leaves_an_excluded_hall_skill_nowhere_a_harness_reads() {
    let (_g, root) = skills_hall();
    // A hall an earlier ivar synced: both skills linked at the root.
    for id in ["keep", "drop"] {
        crate::test_support::legacy_root_link(
            &root,
            id,
            crate::domain::skill_sync::TargetId::Claude,
        );
    }
    crate::action::skill::sync::sync(&Ctx::new(root.clone())).unwrap();

    for (n, provider) in SKILL_PROVIDERS.into_iter().enumerate() {
        let names = view_skill_dirs(
            &root,
            provider,
            &format!("00000000-0000-4000-8000-00000000000{n}"),
            Some("lean"),
        );
        assert_eq!(names, vec!["keep"], "{provider}");
    }
    let at_root = root_skill_dirs(&root);
    assert!(
        !at_root.iter().any(|name| name == "keep" || name == "drop"),
        "no hall skill dir at the hall root exposes a hall skill: {at_root:?}"
    );
}

#[test]
fn a_session_without_a_profile_gets_every_hall_skill_in_its_view_dir() {
    let (_g, root) = skills_hall();
    for (n, provider) in SKILL_PROVIDERS.into_iter().enumerate() {
        let names = view_skill_dirs(
            &root,
            provider,
            &format!("00000000-0000-4000-8000-00000000001{n}"),
            None,
        );
        assert_eq!(names, vec!["drop", "keep"], "{provider}");
    }
}

#[test]
fn the_first_session_after_a_clone_has_its_skills_before_any_sync() {
    let (_g, root) = skills_hall();
    // A fresh clone: sources are committed, nothing is linked and no state exists.
    assert!(
        !root_skill_dirs(&root)
            .iter()
            .any(|n| n == "keep" || n == "drop")
    );
    assert!(
        crate::store::skill::read(&root, crate::domain::skill::SkillRoot::Hall)
            .unwrap()
            .is_none()
    );

    let ctx = Ctx::new(root.clone());
    let session = start_detached(&ctx, Some("lean")).unwrap();

    let dir = Layout::at(root.clone())
        .discovery_session(&crate::domain::name::SessionId::new(&session).unwrap())
        .join(crate::domain::provider::Provider::ClaudeCode.skills_dir());
    assert!(dir.join("keep/SKILL.md").exists());
    assert!(!dir.join("drop").exists());
    let plain = start_detached(&ctx, None).unwrap();
    let dir = Layout::at(root.clone())
        .discovery_session(&crate::domain::name::SessionId::new(&plain).unwrap())
        .join(crate::domain::provider::Provider::ClaudeCode.skills_dir());
    assert!(dir.join("keep/SKILL.md").exists() && dir.join("drop/SKILL.md").exists());
}

#[test]
fn a_disabled_hall_skill_is_not_delivered_to_a_session() {
    let (_g, root) = skills_hall();
    let mut disabled = crate::store::skill::DisabledSkills::default();
    disabled.disabled.insert("drop".to_owned());
    crate::store::skill::write_disabled(&root, &disabled).unwrap();
    let names = view_skill_dirs(
        &root,
        crate::domain::provider::Provider::Codex,
        "00000000-0000-4000-8000-000000000020",
        None,
    );
    assert_eq!(names, vec!["keep"]);
}

#[test]
fn skill_filtering_never_touches_the_guard_wiring() {
    let (_g, root) = skills_hall();
    let ctx = Ctx::new(root.clone());
    crate::action::sync::sync(&ctx, &crate::action::sync::SyncInput::default()).unwrap();
    crate::test_support::legacy_root_link(
        &root,
        "keep",
        crate::domain::skill_sync::TargetId::Claude,
    );
    let layout = Layout::at(root.clone());
    let mut wiring = layout.guard_protected_paths();
    wiring.push(root.join(".codex/config.toml"));
    wiring.push(root.join(crate::domain::provider::Provider::CLAUDE_SETTINGS));
    let read =
        || -> Vec<Option<Vec<u8>>> { wiring.iter().map(|p| std::fs::read(p).ok()).collect() };
    let before = read();
    assert!(before.iter().any(Option::is_some), "the hall has wiring");

    crate::action::skill::sync::sync(&ctx).unwrap();
    crate::action::sync::sync(&ctx, &crate::action::sync::SyncInput::default()).unwrap();
    start_detached(&ctx, Some("lean")).unwrap();

    assert_eq!(read(), before);
}

#[test]
fn a_claude_code_profile_with_an_allow_list_for_a_server_is_refused_naming_it() {
    let context = serde_json::json!({"profiles": {"lean": {"mcp": {"docs": {"allow": ["read"]}}}}});
    let (_g, root) = hall(&context, None);
    let resolved = Resolved::implicit(profile::Choice::Implicit);
    assert!(ensure_filters_supported(&resolved, Provider::ClaudeCode).is_ok());

    let layers = Layers {
        hall: crate::store::manifest::Manifest::read(&Layout::at(root.clone()))
            .unwrap()
            .unwrap()
            .context_profiles(),
        local: Default::default(),
    };
    let lean = profile::resolve(&layers, Some("lean")).unwrap();

    let failure = ensure_filters_supported(&lean, Provider::ClaudeCode).unwrap_err();
    assert_eq!(failure.code, "profile.mcp_allow_unsupported");
    assert!(failure.what.contains("`docs`"), "{}", failure.what);
    assert!(ensure_filters_supported(&lean, Provider::Codex).is_ok());
}
