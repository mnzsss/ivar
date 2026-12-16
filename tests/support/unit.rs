//! The unit-test adapter: linked from `src/lib.rs` as `crate::test_support`,
//! so library unit tests keep `use crate::test_support::…` unchanged.
//!
//! `#[cfg(test)]` items are not part of the compiled library, which is why
//! integration tests under `tests/` cannot see this module — they link
//! [`integration`](integration) instead. Both adapters pull their
//! implementation from [`shared`](shared), so the two boundaries share one
//! helper set rather than two drifting copies. It also links `fake_gh.rs`,
//! the same fake `gh` the integration adapter puts on `PATH`, and points this
//! thread's `gh` at it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use camino::{Utf8Path, Utf8PathBuf};
use tempfile::TempDir;

use crate::action::Ctx;
use crate::action::hall::{self, InitInput};

#[path = "shared.rs"]
mod shared;

pub(crate) use shared::{
    canonical_temp_dir, empty_repo, git, hall_root, seeded_repo, sweep_temp_dirs, temp_ceilings,
    utf8_temp_dir, write_executable,
};

#[path = "template.rs"]
mod template;

pub(crate) use template::copied as copied_hall;

#[path = "fake_gh.rs"]
mod fake_gh;

pub(crate) use fake_gh::FakeGh;

#[path = "fake_telegram.rs"]
mod fake_telegram;

pub(crate) use fake_telegram::FakeTelegram;

#[path = "scripted_confirm.rs"]
mod scripted_confirm;

pub(crate) use scripted_confirm::Scripted;

/// Remove the policy section `ivar init` writes into `HALL.md`, leaving a hall
/// without a policy block (the shape every existing hall has).
pub(crate) fn drop_policy_section(root: &Utf8Path) {
    let path = root.join("HALL.md");
    let text = std::fs::read_to_string(&path).unwrap();
    let start = text.find("Standing rules that must always apply").unwrap();
    std::fs::write(&path, &text[..start]).unwrap();
    // Let the reconciler turn the generated root alias back into a symlink.
    let layout = crate::store::layout::Layout::at(root.to_owned());
    if let Some(manifest) = crate::store::manifest::Manifest::read(&layout).unwrap() {
        let _ = crate::action::sync::materialise_instructions(&layout, &manifest);
    }
}

/// `fake`'s `gh` script with its state files in the environment — what a
/// test extends with a one-off switch such as `GH_FAKE_READY_FAIL`.
pub(crate) fn fake_gh_command(fake: &FakeGh) -> crate::infra::proc::Command {
    crate::infra::proc::Command::new("/bin/sh")
        .arg(fake.dir.join("gh").as_str())
        .env("GH_FAKE_STATE", fake.state.as_str())
        .env("GH_FAKE_LOG", fake.log.as_str())
        .env("GH_FAKE_CHECKS", fake.checks.as_str())
}

/// Every `gh` this thread spawns runs `fake` until the guard drops — the
/// in-process counterpart of putting `fake.dir` first on a child's `PATH`.
pub(crate) fn fake_gh_on_this_thread(fake: &FakeGh) -> crate::infra::proc::Redirect {
    crate::infra::proc::redirect_on_this_thread("gh", fake_gh_command(fake))
}

#[path = "fake_t3.rs"]
mod fake_t3;

pub(crate) use fake_t3::FakeT3;

pub(crate) fn fake_t3_command(fake: &FakeT3) -> crate::infra::proc::Command {
    crate::infra::proc::Command::new("/bin/sh")
        .arg(fake.dir.join("t3").as_str())
        .env("T3_FAKE_PROJECTS", fake.projects.as_str())
        .env("T3_FAKE_LOG", fake.log.as_str())
}

pub(crate) fn redirect_t3(to: crate::infra::proc::Command) -> crate::infra::proc::Redirect {
    crate::infra::proc::redirect_on_this_thread(&crate::providers::t3::host::program(), to)
}

pub(crate) fn fake_t3_on_this_thread(fake: &FakeT3) -> crate::infra::proc::Redirect {
    redirect_t3(fake_t3_command(fake))
}

#[path = "fake_docker.rs"]
mod fake_docker;

pub(crate) use fake_docker::FakeDocker;

pub(crate) fn fake_docker_command(fake: &FakeDocker) -> crate::infra::proc::Command {
    crate::infra::proc::Command::new("/bin/sh")
        .arg(fake.dir.join("docker").as_str())
        .env("DOCKER_FAKE_LOG", fake.log.as_str())
}

pub(crate) fn fake_docker_on_this_thread(fake: &FakeDocker) -> crate::infra::proc::Redirect {
    crate::infra::proc::redirect_on_this_thread("docker", fake_docker_command(fake))
}

#[path = "fake_systemctl.rs"]
mod fake_systemctl;

pub(crate) use fake_systemctl::FakeSystemctl;

pub(crate) fn fake_systemctl_command(fake: &FakeSystemctl) -> crate::infra::proc::Command {
    crate::infra::proc::Command::new("/bin/sh")
        .arg(fake.dir.join("systemctl").as_str())
        .env("SYSTEMCTL_FAKE_LOG", fake.log.as_str())
}

pub(crate) fn fake_systemctl_on_this_thread(fake: &FakeSystemctl) -> crate::infra::proc::Redirect {
    crate::infra::proc::redirect_on_this_thread("systemctl", fake_systemctl_command(fake))
}

/// Rewrites the hall manifest to list `claude-code` and `t3`, with `default` as the default.
pub(crate) fn enable_t3_host(root: &Utf8PathBuf, default: crate::domain::provider::Provider) {
    use crate::domain::provider::Provider;
    use crate::store::manifest::{Manifest, Providers};
    let layout = crate::store::layout::Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let updated = manifest
        .with_providers(Providers::new(
            vec![Provider::ClaudeCode, Provider::T3],
            default,
        ))
        .unwrap();
    Manifest::write(&layout, &updated).unwrap();
}

/// Replaces the file at `path` with a hall memory database at schema 4, the
/// last schema without the handoff and message queues, as an older ivar left it.
pub(crate) fn memory_db_at_schema_four(path: &Utf8Path) {
    use crate::store::memory::schema::{
        APPLICATION_ID, MIGRATION_V1, MIGRATION_V2, MIGRATION_V3, MIGRATION_V4,
    };
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{path}{suffix}"));
    }
    let mut conn = rusqlite::Connection::open(path.as_std_path()).unwrap();
    conn.execute_batch(&format!("PRAGMA application_id = {APPLICATION_ID};"))
        .unwrap();
    let tx = conn.transaction().unwrap();
    for migration in [MIGRATION_V1, MIGRATION_V2, MIGRATION_V3, MIGRATION_V4] {
        tx.execute_batch(migration).unwrap();
    }
    tx.execute("UPDATE memory_schema SET version = 4", [])
        .unwrap();
    tx.execute_batch("PRAGMA user_version = 4;").unwrap();
    tx.commit().unwrap();
}

/// Creates a memory database as an ivar that stopped at schema 6 left it: no
/// automation tables yet.
pub(crate) fn memory_db_at_schema_six(path: &Utf8Path) {
    use crate::store::memory::schema::{
        APPLICATION_ID, MIGRATION_V1, MIGRATION_V2, MIGRATION_V3, MIGRATION_V4, MIGRATION_V5,
        MIGRATION_V6,
    };
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{path}{suffix}"));
    }
    let mut conn = rusqlite::Connection::open(path.as_std_path()).unwrap();
    conn.execute_batch(&format!("PRAGMA application_id = {APPLICATION_ID};"))
        .unwrap();
    let tx = conn.transaction().unwrap();
    for migration in [
        MIGRATION_V1,
        MIGRATION_V2,
        MIGRATION_V3,
        MIGRATION_V4,
        MIGRATION_V5,
        MIGRATION_V6,
    ] {
        tx.execute_batch(migration).unwrap();
    }
    tx.execute("UPDATE memory_schema SET version = 6", [])
        .unwrap();
    tx.execute_batch("PRAGMA user_version = 6;").unwrap();
    tx.commit().unwrap();
}

/// Replaces the file at `path` with a hall memory database at schema 7, the
/// last schema without script approvals, as an older ivar left it.
pub(crate) fn memory_db_at_schema_seven(path: &Utf8Path) {
    use crate::store::memory::schema::{
        APPLICATION_ID, MIGRATION_V1, MIGRATION_V2, MIGRATION_V3, MIGRATION_V4, MIGRATION_V5,
        MIGRATION_V6, MIGRATION_V7,
    };
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{path}{suffix}"));
    }
    let mut conn = rusqlite::Connection::open(path.as_std_path()).unwrap();
    conn.execute_batch(&format!("PRAGMA application_id = {APPLICATION_ID};"))
        .unwrap();
    let tx = conn.transaction().unwrap();
    for migration in [
        MIGRATION_V1,
        MIGRATION_V2,
        MIGRATION_V3,
        MIGRATION_V4,
        MIGRATION_V5,
        MIGRATION_V6,
        MIGRATION_V7,
    ] {
        tx.execute_batch(migration).unwrap();
    }
    tx.execute("UPDATE memory_schema SET version = 7", [])
        .unwrap();
    tx.execute_batch("PRAGMA user_version = 7;").unwrap();
    tx.commit().unwrap();
}

/// Replaces the file at `path` with a hall memory database at schema 8, the
/// last schema before fingerprints carried the provider session.
pub(crate) fn memory_db_at_schema_eight(path: &Utf8Path) {
    use crate::store::memory::schema::{
        APPLICATION_ID, MIGRATION_V1, MIGRATION_V2, MIGRATION_V3, MIGRATION_V4, MIGRATION_V5,
        MIGRATION_V6, MIGRATION_V7, MIGRATION_V8,
    };
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{path}{suffix}"));
    }
    let mut conn = rusqlite::Connection::open(path.as_std_path()).unwrap();
    conn.execute_batch(&format!("PRAGMA application_id = {APPLICATION_ID};"))
        .unwrap();
    let tx = conn.transaction().unwrap();
    for migration in [
        MIGRATION_V1,
        MIGRATION_V2,
        MIGRATION_V3,
        MIGRATION_V4,
        MIGRATION_V5,
        MIGRATION_V6,
        MIGRATION_V7,
        MIGRATION_V8,
    ] {
        tx.execute_batch(migration).unwrap();
    }
    tx.execute("UPDATE memory_schema SET version = 8", [])
        .unwrap();
    tx.execute_batch("PRAGMA user_version = 8;").unwrap();
    tx.commit().unwrap();
}

/// A canonicalised hall root with a freshly initialised hall named `acme`.
///
/// Shared by every action-layer unit-test module that needs a real hall to
/// operate against rather than a bare directory: initialising once here means
/// the 14 call sites that used to carry their own byte-identical copy stay in
/// sync automatically when `hall::init`'s input shape changes.
pub(crate) fn seeded_hall() -> (TempDir, Utf8PathBuf) {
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
    (guard, root)
}

/// Writes a token for `server` into the hall at `root`, as `ivar mcp auth` would
/// for a server declared at `https://<server>.test/mcp`.
pub(crate) fn store_mcp_token(
    root: &Utf8Path,
    server: &str,
    refresh_token: Option<&str>,
    expires_at: Option<f64>,
) {
    crate::store::mcp_tokens::write(
        &crate::store::layout::Layout::at(root.to_path_buf()),
        server,
        &crate::store::mcp_tokens::McpToken {
            server_url: format!("https://{server}.test/mcp"),
            token_endpoint: format!("https://{server}.test/token"),
            resource: None,
            client_id: "cid".to_owned(),
            client_secret: None,
            auth_mode: crate::infra::oauth::AuthMode::None,
            access_token: "access".to_owned(),
            refresh_token: refresh_token.map(str::to_owned),
            expires_at,
            account_label: None,
            login_id: None,
        },
    )
    .unwrap();
}

/// Creates the hall's graph database and a live discovery session, returning
/// the session's view dir, so app-layer tests can drive graph commands
/// without importing `store`.
pub(crate) fn graph_session_view(
    root: &Utf8PathBuf,
    session_id: &crate::domain::name::SessionId,
) -> Utf8PathBuf {
    let layout = crate::store::layout::Layout::at(root.clone());
    crate::store::graph::db::GraphDb::open(layout.graph_db().as_std_path()).unwrap();
    let view_dir = layout.discovery_session(session_id);
    crate::infra::fs::ensure_dir(&view_dir).unwrap();
    crate::domain::session::SessionState::new(
        crate::domain::provider::Provider::ClaudeCode,
        "2026-08-29T00:00:00Z",
    )
    .write(&view_dir)
    .unwrap();
    view_dir
}

/// The query text of the latest graph call recorded for `session`.
pub(crate) fn last_graph_query(root: &Utf8PathBuf, session: &str) -> Option<Option<String>> {
    let db_path = crate::store::layout::Layout::at(root.clone()).graph_db();
    crate::store::graph::db::GraphDb::open(db_path.as_std_path())
        .unwrap()
        .last_graph_call(session)
        .unwrap()
        .map(|call| call.query)
}

/// Seeds a hall root's git hooks and config and each provider's hook config,
/// next to unprotected siblings (`.git/objects`, `.git/index`,
/// `.claude/skills`, `docs`).
pub(crate) fn seed_protected_hall_paths(root: &Utf8Path) {
    for dir in [
        ".git/hooks",
        ".git/objects",
        ".claude/skills",
        ".opencode/plugins",
        ".opencode/plugin",
        ".omp/hooks/pre",
        ".omp/extensions",
        "docs",
    ] {
        crate::infra::fs::ensure_dir(&root.join(dir)).unwrap();
    }
    for file in [
        ".git/config",
        ".git/index",
        ".claude/settings.json",
        ".opencode/plugins/ivar.js",
        ".omp/hooks/pre/ivar.js",
        ".omp/extensions/ivar.js",
    ] {
        crate::infra::fs::write_text(&root.join(file), "").unwrap();
    }
}

/// Runs `operation` while another thread holds the graph index lock for
/// ~300 ms, and asserts it only returned after that holder let go.
pub(crate) fn assert_waits_for_index_lock(
    layout: &crate::store::layout::Layout,
    operation: impl FnOnce(),
) {
    use std::sync::atomic::{AtomicBool, Ordering};

    let released = AtomicBool::new(false);
    let (locked_tx, locked_rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let guard = crate::action::graph::lock_index(layout).unwrap();
            locked_tx.send(()).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(300));
            released.store(true, Ordering::SeqCst);
            drop(guard);
        });
        locked_rx.recv().unwrap();
        operation();
        assert!(
            released.load(Ordering::SeqCst),
            "the operation finished while the index lock was still held"
        );
    });
}

pub(crate) fn process_is_gone(pid: &str) -> bool {
    (0..20).any(|_| {
        let gone = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .map_or(true, |stat| stat.split_whitespace().nth(2) == Some("Z"));
        if !gone {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        gone
    })
}

#[derive(Debug, Default)]
pub(crate) struct RecordingSink {
    records: std::sync::Mutex<Vec<crate::action::memory::delivery::DeliveryRecord>>,
}

impl RecordingSink {
    pub(crate) fn records(&self) -> Vec<crate::action::memory::delivery::DeliveryRecord> {
        self.records.lock().unwrap().clone()
    }
}

impl crate::action::memory::delivery::DeliverySink for RecordingSink {
    fn record(
        &self,
        _layout: &crate::store::layout::Layout,
        record: &crate::action::memory::delivery::DeliveryRecord,
    ) {
        self.records.lock().unwrap().push(record.clone());
    }
}

/// Runs `attempt` until `busy` says the lock it took was free.
///
/// `try_lock_exclusive` waits 50 ms on a lock that looks held, because a child
/// forked by another test thread keeps a copy of a just-released lock fd until
/// it execs. On a loaded machine that outlasts the wait, and a test that holds
/// no lock sees "busy". Retrying here, instead of lengthening the wait in
/// production, keeps `analysis_queried` and the hooks from paying for a held
/// lock.
pub(crate) fn until_free<T>(mut attempt: impl FnMut() -> T, busy: impl Fn(&T) -> bool) -> T {
    let mut result = attempt();
    for _ in 0..40 {
        if !busy(&result) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
        result = attempt();
    }
    result
}

/// What an ivar from before hall skills left the session view dir: a symlink
/// at the hall root for `id` (a hall skill that exists) and the state entry
/// that records it as created by ivar. Lets a test start from a hall that
/// still has root links, which sync now only removes and never creates.
pub(crate) fn legacy_root_link(
    root: &camino::Utf8Path,
    id: &str,
    target: crate::domain::skill_sync::TargetId,
) {
    use crate::domain::skill::SkillRoot;
    use crate::domain::skill_sync::{InstallationEntry, ProviderEntry, State};
    let source = root.join(".ivar/skills").join(id);
    let relative = crate::store::skill::target_path(target, id);
    let link = root.join(&relative);
    crate::infra::fs::ensure_dir(link.parent().unwrap()).unwrap();
    crate::infra::fs::replace_symlink_if_changed(&source, &link).unwrap();
    let mut state: State = crate::store::skill::read(root, SkillRoot::Hall)
        .unwrap()
        .unwrap_or_default();
    let entry = state
        .installations
        .entry(id.to_owned())
        .or_insert_with(|| InstallationEntry {
            source_path: source.clone(),
            source_hash: "mtime:1".to_owned(),
            installed_at: "1Z".to_owned(),
            commit_sha: None,
            providers: std::collections::HashMap::new(),
        });
    entry.providers.insert(
        target,
        ProviderEntry {
            target_path: relative,
            rendered_hash: "mtime:1".to_owned(),
            linked_at: "1Z".to_owned(),
            mode: Some(crate::domain::skill::RenderMode::Symlink),
        },
    );
    crate::store::skill::write(root, SkillRoot::Hall, &state).unwrap();
}

/// Materialise a discovery session under the hall's default provider, the way
/// `session start` does, and return its view dir and the skills dir in it.
pub(crate) fn open_session(
    root: &camino::Utf8Path,
    profile: Option<&str>,
) -> (camino::Utf8PathBuf, camino::Utf8PathBuf) {
    let layout = crate::store::layout::Layout::at(root.to_owned());
    let manifest = crate::store::manifest::Manifest::read(&layout)
        .unwrap()
        .unwrap();
    let provider = manifest.providers().default_provider();
    let view = layout.discovery_session(
        &crate::domain::name::SessionId::new("0190a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b").unwrap(),
    );
    let mut state = crate::domain::session::SessionState::new(provider, "2026-01-01T00:00:00Z");
    state.profile = profile.map(str::to_owned);
    crate::action::session::view::materialise(&layout, &manifest, None, provider, &view).unwrap();
    state.write(&view).unwrap();
    let skills = view.join(provider.skills_dir());
    (view, skills)
}

/// Whether anything, a dangling symlink included, exists at `path`.
pub(crate) fn link_exists(path: &camino::Utf8Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// Wait for a fake loopback upstream connection with a test deadline.
pub(crate) fn accept_loopback(listener: &std::net::TcpListener) -> std::net::TcpStream {
    use std::io::ErrorKind;
    use std::time::{Duration, Instant};

    listener.set_nonblocking(true).unwrap();
    let start = Instant::now();
    loop {
        let accepted = listener.accept();
        if accepted
            .as_ref()
            .is_err_and(|error| error.kind() == ErrorKind::WouldBlock)
        {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "no upstream connection"
            );
            std::thread::sleep(Duration::from_millis(1));
            continue;
        }
        let (stream, _) = accepted.unwrap();
        stream.set_nonblocking(false).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        return stream;
    }
}

/// A test hall `ivar` left a read-only dir in outlives its guard, and the
/// sweep of a later process removes it once the owning process is gone.
#[test]
fn a_sweep_removes_the_read_only_hall_of_an_exited_process() {
    let (guard, root) = hall_root();
    let main = root.join(".ivar/repos/api/main");
    std::fs::create_dir_all(&main).unwrap();
    std::fs::write(main.join("README.md"), "").unwrap();
    let mut perms = std::fs::metadata(&main).unwrap().permissions();
    perms.set_readonly(true);
    std::fs::set_permissions(&main, perms).unwrap();
    let top = guard.path().to_path_buf();
    drop(guard);
    assert!(
        top.exists(),
        "the read-only dir no longer outlives its guard"
    );
    let (_registry_guard, registry) = utf8_temp_dir();
    // No process has this pid.
    std::fs::write(registry.join("4294967295"), format!("{}\n", top.display())).unwrap();

    sweep_temp_dirs(registry.as_std_path());

    assert!(!top.exists(), "{} was left behind", top.display());
}
