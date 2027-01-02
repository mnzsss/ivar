//! Read remote preference changes in a detached process and leave the result
//! where the guard can read it. The pages themselves arrive through hall sync.

use camino::Utf8Path;
use serde::{Deserialize, Serialize};

use super::hall_sync::ivar_program;
use super::preference_state::{MAX_LINE_CHARS, REMOVED_RANK, preference_state_dir, safe_state_dir};
use super::preferences::{expiry, is_expired, preference_line, preference_rank};
use crate::action::session::env::SessionEnv;
use crate::action::{Ctx, discover_hall, read_manifest};
use crate::domain::memory_page::{MAX_SHARED_PAGE_BYTES, is_preference_path};
use crate::domain::session::{epoch_secs_from_rfc3339, rfc3339_now};
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::git::{self, Git, IncomingFile, IncomingFilter, Upstream};
use crate::infra::{fs, hash, proc};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::memory::page_source::{parse_page, read_shared_bytes};

const FETCH_EVERY_SECS: i64 = 10 * 60;

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct Incoming {
    pub(super) source: IncomingSource,
    pub(super) pages: Vec<IncomingPage>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct IncomingSource {
    branch: String,
    upstream: Upstream,
    head: String,
}

impl IncomingSource {
    pub(super) fn read(root: &Utf8Path, git: &impl Git) -> Result<Option<Self>, git::Error> {
        let state = git.repo_state(root)?;
        let (Some(branch), Some(upstream), None) = (state.branch, state.upstream, state.operation)
        else {
            return Ok(None);
        };
        let head = git.head_commit(root)?;
        Ok(Some(Self {
            branch,
            upstream,
            head,
        }))
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub(super) struct IncomingPage {
    pub(super) path: String,
    /// The entry counts only while the local file still matches.
    pub(super) local_sha256: Option<String>,
    /// None when the remote has no live page.
    pub(super) sha256: Option<String>,
    // Old entries lack enough information to tell whether they are still live.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub(super) expires_at: Option<i64>,
    pub(super) rank: u8,
    pub(super) line: String,
}

/// Claim the interval before spawning. A separate lock keeps concurrent guard
/// calls from launching two children without holding a lock during networking.
pub(crate) fn start_if_due(layout: &Layout, dir: &Utf8Path, cwd: &Utf8Path, now: i64) {
    if !safe_state_dir(dir)
        || !read_manifest(layout).is_ok_and(|manifest| automatic_sync(&manifest))
    {
        return;
    }
    let Some(program) = ivar_program() else {
        return;
    };
    let stamp = dir.join("fetch.stamp");
    let Ok(Some(_claim)) = fs::try_lock_exclusive(&dir.join("fetch.stamp.lock")) else {
        return;
    };
    let last = read_regular_text(&stamp).and_then(|text| text.trim().parse::<i64>().ok());
    if last.is_some_and(|last| (0..FETCH_EVERY_SECS).contains(&now.saturating_sub(last))) {
        return;
    }
    if fs::write_atomic(&stamp, now.to_string().as_bytes()).is_err() {
        return;
    }
    let log = dir.join("fetch.log");
    // Only the last run is worth keeping.
    let _ = fs::remove_file(&log);
    let command = proc::Command::new(program)
        .args(["memory", "fetch-preferences"])
        .cwd(cwd);
    let _ = proc::detach_to_log(&command, &log);
}

fn automatic_sync(manifest: &Manifest) -> bool {
    manifest.auto_commit() && manifest.auto_push()
}

/// What the background preference fetch recorded.
#[derive(Debug, Serialize)]
pub struct PreferenceFetch {
    /// Preferences that changed on the remote and are still pending here.
    pub changed: usize,
}

impl WriteHuman for PreferenceFetch {
    fn write_human(&self, w: &mut impl std::io::Write) -> std::io::Result<()> {
        writeln!(w, "{} changed on the remote", self.changed)
    }
}

/// Fetch preference notices for the session or hall containing the cwd.
///
/// # Errors
///
/// Fails outside a hall or when the remote read or state write fails.
pub fn fetch_preferences(ctx: &Ctx) -> Outcome<PreferenceFetch> {
    let env = SessionEnv::resolve_by_cwd(&ctx.cwd)?;
    let layout = match &env {
        Some(env) => Layout::at(env.hall.clone()),
        None => discover_hall(ctx)?,
    };
    let dir = preference_state_dir(env.as_ref(), &layout);
    let now = epoch_secs_from_rfc3339(&rfc3339_now()).unwrap_or(i64::MAX);
    let changed = fetch_into(&layout, &dir, &git::System, now)?;
    Ok(Report::new(PreferenceFetch { changed }))
}

/// A failed read leaves the previous cache intact.
fn fetch_into(layout: &Layout, dir: &Utf8Path, git: &impl Git, now: i64) -> Result<usize, Failure> {
    if !safe_state_dir(dir) || !automatic_sync(&read_manifest(layout)?) {
        return Ok(0);
    }
    let Some(_lock) = fs::try_lock_exclusive(&dir.join("fetch.lock"))? else {
        return Ok(0);
    };
    let Some(source) = IncomingSource::read(layout.root(), git)? else {
        return Ok(0);
    };
    let mut pages = Vec::new();
    git.visit_incoming_files(
        layout.root(),
        &source.upstream,
        &dir.join("objects"),
        &source.head,
        &IncomingFilter {
            under: Utf8Path::new("docs/memory/preference"),
            accepts: is_preference_path,
            max_blob_bytes: MAX_SHARED_PAGE_BYTES,
        },
        &mut |file| {
            if let Some(page) = incoming_page(layout, &file, now) {
                pages.push(page);
            }
        },
    )?;
    let incoming = Incoming { source, pages };
    let text = serde_json::to_vec(&incoming)
        .map_err(|error| Failure::failed("memory.preference_fetch", error.to_string()))?;
    fs::write_atomic(&dir.join("incoming.json"), &text)?;
    Ok(incoming.pages.len())
}

fn incoming_page(layout: &Layout, file: &IncomingFile, now: i64) -> Option<IncomingPage> {
    let path = file.path.as_str();
    let local_sha256 = local_hash(layout, path)?;
    let remote = file.content.as_deref().and_then(|bytes| {
        let page = parse_page(path, std::str::from_utf8(bytes).ok()?).ok()?;
        (!is_expired(&page, Some(now))).then(|| (page, hash::bytes(bytes)))
    });
    let (rank, line, sha256, expires_at) = match (remote, &local_sha256) {
        (Some((_, sha256)), Some(local)) if sha256 == *local => return None,
        (Some((page, sha256)), local) => {
            let verb = if local.is_some() { "changed" } else { "new" };
            let line = format!("{verb}: {}", preference_line(&page));
            (preference_rank(&page), line, Some(sha256), expiry(&page))
        }
        (None, Some(_)) => (REMOVED_RANK, format!("removed: {path}"), None, None),
        (None, None) => return None,
    };
    Some(IncomingPage {
        path: path.to_owned(),
        local_sha256,
        sha256,
        expires_at,
        rank,
        // Keep enough text for the notice renderer to detect truncation.
        line: line.chars().take(MAX_LINE_CHARS + 1).collect(),
    })
}

/// Avoid following symlinks or waiting on pipes in agent-writable directories.
pub(super) fn read_regular_text(path: &Utf8Path) -> Option<String> {
    std::fs::symlink_metadata(path)
        .ok()?
        .is_file()
        .then_some(())?;
    fs::read_text(path).ok().flatten()
}

/// The outer option distinguishes an unreadable page from an absent one.
pub(super) fn local_hash(layout: &Layout, rel: &str) -> Option<Option<String>> {
    match std::fs::symlink_metadata(layout.root().join(rel)) {
        Ok(_) => Some(Some(hash::bytes(&read_shared_bytes(layout.root(), rel)?))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/memory/preference_fetch.rs"]
mod tests;
