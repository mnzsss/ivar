//! The local activation pointer and receipts, format 1. Activation writes
//! them; everything here only reads and verifies.

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};

use super::state::confined;
use crate::error::Failure;
use crate::infra::{fs, hash};
use crate::store::layout::GlobalLayout;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Claude,
    Codex,
}

impl Provider {
    pub const ALL: [Self; 2] = [Self::Claude, Self::Codex];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Instructions,
    Model,
    SessionStart,
    Skill,
}

impl Kind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Instructions => "instructions",
            Self::Model => "model",
            Self::SessionStart => "session_start",
            Self::Skill => "skill",
        }
    }
}

/// A verified value of a receipt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Stored {
    Missing,
    File(Vec<u8>),
    Link(String),
}

#[derive(Debug)]
pub struct ReceiptTarget {
    pub provider: Provider,
    pub kind: Kind,
    pub skill_id: Option<String>,
    pub path: Utf8PathBuf,
    pub before: Stored,
    pub after: Stored,
    pub file_before: Stored,
    pub file_after: Stored,
}

#[derive(Debug)]
pub struct Receipt {
    pub receipt_id: String,
    pub repo_identity: String,
    pub oid: String,
    pub prior_receipt_id: Option<String>,
    pub targets: Vec<ReceiptTarget>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Active {
    pub repo_identity: String,
    pub oid: String,
    pub receipt_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pointer {
    schema: u32,
    transaction_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    active: Option<Active>,
}

/// The active installation: the pointer and the receipt it names.
#[derive(Debug)]
pub struct Installed {
    pub transaction_id: String,
    pub receipt: Receipt,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Descriptor {
    Missing {},
    File { sha256: String },
    Link { target: String },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTarget {
    provider: Provider,
    kind: Kind,
    #[serde(deserialize_with = "Option::deserialize")]
    skill_id: Option<String>,
    path: Utf8PathBuf,
    before: Descriptor,
    after: Descriptor,
    file_before: Descriptor,
    file_after: Descriptor,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Recorded {
    Apply,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawReceipt {
    schema: u32,
    receipt_id: String,
    repo_identity: String,
    oid: String,
    #[serde(deserialize_with = "Option::deserialize")]
    prior_receipt_id: Option<String>,
    #[serde(rename = "operation")]
    _operation: Recorded,
    targets: Vec<RawTarget>,
}

fn conflict(what: &str) -> Failure {
    Failure::blocked(
        "profile.state_conflict",
        format!("the local profile state is not usable: {what}"),
    )
}

pub(super) fn is_hex(text: &str, length: usize) -> bool {
    text.len() == length
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_identity(text: &str) -> bool {
    text.strip_prefix("origin-sha256:")
        .is_some_and(|digest| is_hex(digest, 64))
}

fn is_oid(text: &str) -> bool {
    is_hex(text, 40) || is_hex(text, 64)
}

fn is_receipt_id(text: &str) -> bool {
    uuid::Uuid::parse_str(text)
        .is_ok_and(|id| id.get_version_num() == 4 && id.hyphenated().to_string() == text)
}

/// Read a regular, confined state file; `None` when it is absent.
fn state_file(
    layout: &GlobalLayout,
    relative: &str,
    private: bool,
) -> Result<Option<Vec<u8>>, Failure> {
    let unsafe_file = || conflict("a state file is linked, irregular or unreadable");
    let Some(meta) = confined(layout.root(), relative).map_err(|_| unsafe_file())? else {
        return Ok(None);
    };
    if !meta.is_file() {
        return Err(unsafe_file());
    }
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(conflict("a protected image is open to other users"));
        }
    }
    Ok(fs::read_bytes(&layout.root().join(relative))?)
}

/// Read the active installation. `None` when nothing was ever activated, or
/// the pointer says nothing is.
///
/// # Errors
///
/// Refuses any present state that cannot be verified completely; it is never
/// taken for a first adoption.
pub fn read_active(layout: &GlobalLayout) -> Result<Option<Installed>, Failure> {
    let Some(bytes) = state_file(layout, "profile/active.json", false)? else {
        return Ok(None);
    };
    let pointer: Pointer =
        serde_json::from_slice(&bytes).map_err(|_| conflict("invalid active pointer"))?;
    if pointer.schema != 1 {
        return Err(conflict("unknown active pointer schema"));
    }
    let Some(active) = pointer.active else {
        return Ok(None);
    };
    let receipt = read_receipt(layout, &active.receipt_id)?;
    if receipt.repo_identity != active.repo_identity || receipt.oid != active.oid {
        return Err(conflict("the receipt does not match the active pointer"));
    }
    Ok(Some(Installed {
        transaction_id: pointer.transaction_id,
        receipt,
    }))
}

/// Read and verify one receipt and every image it names.
///
/// # Errors
///
/// Refuses a malformed id or receipt and any missing, linked or altered image.
pub fn read_receipt(layout: &GlobalLayout, id: &str) -> Result<Receipt, Failure> {
    if !is_receipt_id(id) {
        return Err(conflict("invalid receipt id"));
    }
    let folder = format!("profile/receipts/{id}");
    let bytes = state_file(layout, &format!("{folder}/receipt.json"), false)?
        .ok_or_else(|| conflict("missing receipt"))?;
    let raw: RawReceipt =
        serde_json::from_slice(&bytes).map_err(|_| conflict("invalid receipt"))?;
    if raw.schema != 1
        || raw.receipt_id != id
        || !is_identity(&raw.repo_identity)
        || !is_oid(&raw.oid)
        || raw
            .prior_receipt_id
            .as_deref()
            .is_some_and(|prior| !is_receipt_id(prior) || prior == id)
    {
        return Err(conflict("invalid receipt fields"));
    }
    let mut targets: Vec<ReceiptTarget> = Vec::new();
    let mut identities = BTreeSet::new();
    for (index, target) in raw.targets.into_iter().enumerate() {
        let link = target.kind == Kind::Skill;
        if link != target.skill_id.is_some()
            || !identities.insert((target.provider, target.kind, target.skill_id.clone()))
        {
            return Err(conflict("invalid or duplicate receipt element"));
        }
        let load = |descriptor: Descriptor, field: &str| match descriptor {
            Descriptor::Missing {} => Ok(Stored::Missing),
            Descriptor::Link { target } if link => Ok(Stored::Link(target)),
            Descriptor::File { sha256 } if !link => {
                let image = format!("{folder}/images/{index}/{field}");
                let bytes = state_file(layout, &image, true)?
                    .ok_or_else(|| conflict("missing receipt image"))?;
                if hash::bytes(&bytes) != sha256 {
                    return Err(conflict("a receipt image does not match its hash"));
                }
                Ok(Stored::File(bytes))
            }
            _ => Err(conflict("a receipt value does not fit its element")),
        };
        let target = ReceiptTarget {
            before: load(target.before, "before")?,
            after: load(target.after, "after")?,
            file_before: load(target.file_before, "file_before")?,
            file_after: load(target.file_after, "file_after")?,
            provider: target.provider,
            kind: target.kind,
            skill_id: target.skill_id,
            path: target.path,
        };
        if let Some(previous) = targets.last() {
            let order = |t: &ReceiptTarget| {
                (
                    t.path.as_str().to_owned(),
                    t.provider,
                    t.kind,
                    t.skill_id.clone(),
                )
            };
            if order(previous) >= order(&target) {
                return Err(conflict("receipt elements are out of order"));
            }
            if previous.path == target.path
                && (previous.file_before != target.file_before
                    || previous.file_after != target.file_after)
            {
                return Err(conflict("one destination has differing images"));
            }
        }
        targets.push(target);
    }
    Ok(Receipt {
        receipt_id: raw.receipt_id,
        repo_identity: raw.repo_identity,
        oid: raw.oid,
        prior_receipt_id: raw.prior_receipt_id,
        targets,
    })
}

#[cfg(test)]
#[path = "../../../tests/unit/store/harness_profile/receipt.rs"]
mod tests;
