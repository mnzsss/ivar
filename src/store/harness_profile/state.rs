//! The local, never versioned state of the profile under
//! `~/.ivar/global/profile/`.

use std::collections::BTreeSet;
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

use crate::error::Failure;
use crate::infra::fs;
use crate::store::layout::GlobalLayout;

const JOURNAL: &str = "profile/journal/current.json";

#[must_use]
pub fn snapshots(layout: &GlobalLayout) -> Utf8PathBuf {
    layout.root().join("profile/snapshots")
}

/// What is at a path of the state folder, following no link below `root`.
///
/// `Ok(None)` when it is absent. Anything that is a link, or reached through
/// one, is an error.
pub(crate) fn confined(root: &Utf8Path, relative: &str) -> io::Result<Option<std::fs::Metadata>> {
    let mut path = root.to_owned();
    let mut parts = relative.split('/').peekable();
    while let Some(part) = parts.next() {
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_symlink() || (parts.peek().is_some() && !meta.is_dir()) => {
                return Err(io::Error::from(io::ErrorKind::InvalidData));
            }
            Ok(meta) if parts.peek().is_none() => return Ok(Some(meta)),
            Ok(_) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        }
    }
    Ok(None)
}

/// Where an unfinished profile change is recorded.
#[must_use]
pub fn journal_path(layout: &GlobalLayout) -> Utf8PathBuf {
    layout.root().join(JOURNAL)
}

/// Whether there is a journal to recover from.
///
/// # Errors
///
/// Refuses a journal path that is linked, irregular or unreadable.
pub fn journal_exists(layout: &GlobalLayout) -> Result<bool, Failure> {
    match confined(layout.root(), JOURNAL) {
        Ok(None) => Ok(false),
        Ok(Some(meta)) if meta.is_file() => Ok(true),
        _ => Err(Failure::blocked(
            "profile.invalid_journal",
            "invalid profile recovery path",
        )),
    }
}

/// Whether a journal, readable or not, asks for recovery.
#[must_use]
pub fn journal_pending(layout: &GlobalLayout) -> bool {
    journal_exists(layout).unwrap_or(true)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    Apply,
    Rollback,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewRequest {
    #[serde(deserialize_with = "Option::deserialize")]
    pub revision: Option<String>,
}

/// The disposable record of one preview. It holds the request only, so that
/// applying it recomputes everything else.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PreviewRecord {
    pub schema: u32,
    pub fingerprint: String,
    pub operation: Operation,
    pub request: PreviewRequest,
}

fn record_path(fingerprint: &str) -> Result<String, Failure> {
    if !super::receipt::is_hex(fingerprint, 64) {
        return Err(Failure::blocked(
            "profile.invalid_preview",
            "a profile fingerprint is 64 lowercase hexadecimal characters",
        ));
    }
    Ok(format!("profile/previews/{fingerprint}.json"))
}

fn unsafe_state() -> Failure {
    Failure::blocked(
        "profile.invalid_preview",
        "the local profile preview state is missing or not safe to use",
    )
}

/// Keep a preview, readable by its owner only.
///
/// # Errors
///
/// Refuses a malformed fingerprint, a linked state folder or a failed write.
pub fn write_preview(layout: &GlobalLayout, record: &PreviewRecord) -> Result<(), Failure> {
    let relative = record_path(&record.fingerprint)?;
    confined(layout.root(), &relative).map_err(|_| unsafe_state())?;
    let path = layout.root().join(relative);
    let mut bytes = serde_json::to_vec_pretty(record).map_err(|_| unsafe_state())?;
    bytes.push(b'\n');
    fs::write_sensitive_atomic(&path, &bytes)?;
    Ok(())
}

/// Read back a preview.
///
/// # Errors
///
/// Refuses a malformed, missing, linked or unknown record.
pub fn read_preview(layout: &GlobalLayout, fingerprint: &str) -> Result<PreviewRecord, Failure> {
    let relative = record_path(fingerprint)?;
    if !matches!(confined(layout.root(), &relative), Ok(Some(meta)) if meta.is_file()) {
        return Err(unsafe_state());
    }
    let bytes = fs::read_bytes(&layout.root().join(relative))
        .map_err(|_| unsafe_state())?
        .ok_or_else(unsafe_state)?;
    let record: PreviewRecord = serde_json::from_slice(&bytes).map_err(|_| unsafe_state())?;
    let revision_fits = match record.operation {
        Operation::Apply => record
            .request
            .revision
            .as_deref()
            .is_some_and(super::receipt::is_oid),
        Operation::Rollback => record.request.revision.is_none(),
    };
    if record.schema != 1 || record.fingerprint != fingerprint || !revision_fits {
        return Err(unsafe_state());
    }
    Ok(record)
}

#[cfg(test)]
#[path = "../../../tests/unit/store/harness_profile/state.rs"]
mod tests;

pub(crate) fn restricted(layout: &GlobalLayout) -> bool {
    journal_pending(layout) || enrolled(layout)
}

fn enrolled(layout: &GlobalLayout) -> bool {
    match super::receipt::read_active(layout) {
        Ok(pointer) => pointer.is_some_and(|pointer| pointer.active.is_some()),
        Err(_) => true,
    }
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Pause {
    ManagedSkills(BTreeSet<String>),
    Unverified,
}

pub(crate) fn skills_paused(layout: &GlobalLayout) -> Option<Pause> {
    let installed = match super::receipt::read_installed(layout) {
        Ok(installed) => installed?,
        Err(_) => return Some(Pause::Unverified),
    };
    // Include removed skills: rollback can restore the link recorded in before.
    let ids: BTreeSet<_> = installed
        .receipt
        .targets
        .into_iter()
        .filter(|target| target.kind == super::receipt::Kind::Skill)
        .filter_map(|target| target.skill_id)
        .collect();
    (!ids.is_empty()).then_some(Pause::ManagedSkills(ids))
}
