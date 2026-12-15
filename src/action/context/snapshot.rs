//! Writing context snapshots: the named ones `inspect --save` keeps and the
//! automatic one of each session start.

use camino::Utf8PathBuf;

use crate::action::{Ctx, discover_hall};
use crate::domain::context::Record;
use crate::domain::context::profile::Resolved;
use crate::domain::context::usage::Harness;
use crate::domain::provider::Provider;
use crate::domain::session::rfc3339_now;
use crate::error::{Failure, FixAction, Warning};
use crate::store::layout::Layout;
use crate::store::memory::context::{self as store, Header, SNAPSHOT_RETENTION_DAYS};
use crate::store::memory::db::MemoryDb;
use crate::store::memory::retention::cutoff_before;

use super::inspect::{DEFAULT_MODEL, InspectInput, inventory};

/// Why a read cannot use a `memory.db` an older ivar wrote: a read never
/// migrates it, and saying the snapshot is missing would invite a save that
/// hides what changed.
pub(super) fn outdated_store(found: i64, current: i64) -> Failure {
    Failure::blocked(
        "context.memory_outdated",
        format!(
            "memory.db is outdated: it has schema {found} and this ivar reads schema {current}; \
             this command never migrates it"
        ),
    )
    .fix(
        FixAction::safe(
            "context.migrate_memory",
            "Migrate memory.db with `ivar memory status` from a session that can write `.ivar/`, then run the command again.",
        )
        .command("ivar memory status"),
    )
}

/// Keep `records` under `name`.
pub(super) fn save_named(
    layout: &Layout,
    name: &str,
    model: &str,
    records: &[Record],
) -> Result<(), Failure> {
    if name.is_empty() || name.contains(char::is_whitespace) {
        return Err(Failure::blocked(
            "context.invalid_snapshot_name",
            "a snapshot name is one word",
        ));
    }
    write(
        layout,
        Some(name.to_owned()),
        String::new(),
        model,
        &implicit_hash(),
        records,
    )
    .map_err(|e| Failure::failed("context.snapshot_failed", e))
}

/// The automatic snapshot of a session that just started in `view_dir`. A
/// failure is a warning: it never stops the session.
///
/// `profile_hash` is the hash of the profile the session resolved to, so the
/// snapshot says which configuration produced the inventory.
pub(crate) fn on_session_start(
    view_dir: &Utf8PathBuf,
    session_id: &str,
    provider: Provider,
    profile_hash: &str,
) -> Option<Warning> {
    if !super::capabilities::supports_context(provider) {
        return None;
    }
    // Unit tests start many sessions and must not walk the developer's home.
    let input = InspectInput {
        hall_only: cfg!(test),
        ..InspectInput::default()
    };
    let take = || -> Result<(), String> {
        let ctx = Ctx::new(view_dir.clone());
        let layout = discover_hall(&ctx).map_err(|e| e.what)?;
        let records = inventory(&ctx, &layout, &input, DEFAULT_MODEL).map_err(|e| e.what)?;
        write(
            &layout,
            None,
            session_id.to_owned(),
            DEFAULT_MODEL,
            profile_hash,
            &records,
        )
    };
    take()
        .err()
        .map(|e| Warning::new("context.snapshot_failed", session_id.to_owned(), e))
}

pub(crate) fn native_key(harness: Harness, native_session_id: &str) -> String {
    format!("native:{}:{native_session_id}", harness.as_str())
}

/// Save the start inventory for a session without a bound ivar session.
pub(crate) fn on_native_session_start(
    layout: &Layout,
    harness: Harness,
    native_session_id: &str,
) -> Result<(), Failure> {
    let input = InspectInput {
        hall_only: cfg!(test),
        ..InspectInput::default()
    };
    let ctx = Ctx::new(layout.root().to_owned());
    let records = inventory(&ctx, layout, &input, DEFAULT_MODEL)?;
    write(
        layout,
        None,
        native_key(harness, native_session_id),
        DEFAULT_MODEL,
        &implicit_hash(),
        &records,
    )
    .map_err(|e| Failure::failed("context.snapshot_failed", e))
}

pub(crate) fn run_native(ctx: &Ctx, native: &str) -> Result<(), Failure> {
    let invalid = || {
        Failure::blocked(
            "context.invalid_native_session",
            "expected <claude-code|codex>:<id>, where id contains only letters, digits, `-` and `_`",
        )
    };
    let (harness, id) = native.split_once(':').ok_or_else(invalid)?;
    let harness = match harness {
        "claude-code" => Harness::ClaudeCode,
        "codex" => Harness::Codex,
        _ => return Err(invalid()),
    };
    if id.is_empty()
        || !id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(invalid());
    }
    on_native_session_start(&discover_hall(ctx)?, harness, id)
}

fn write(
    layout: &Layout,
    name: Option<String>,
    session_id: String,
    model: &str,
    profile_hash: &str,
    records: &[Record],
) -> Result<(), String> {
    let mut db = MemoryDb::open(layout.memory_db().as_std_path()).map_err(|e| e.to_string())?;
    let header = Header {
        name,
        session_id,
        created_at: rfc3339_now(),
        model: model.to_owned(),
        profile_hash: profile_hash.to_owned(),
    };
    store::save(db.conn_mut(), &header, records).map_err(|e| e.to_string())?;
    let now = crate::action::memory::drain::epoch_secs_now();
    store::prune(db.conn(), &cutoff_before(now, SNAPSHOT_RETENTION_DAYS))
        .map(drop)
        .map_err(|e| e.to_string())
}

/// The hash of the implicit `all` profile: what a named snapshot of an
/// inventory nobody resolved a profile for records.
fn implicit_hash() -> String {
    Resolved::implicit(crate::domain::context::profile::Choice::Implicit).hash
}

#[cfg(test)]
#[path = "../../../tests/unit/action/context/snapshot.rs"]
mod tests;
