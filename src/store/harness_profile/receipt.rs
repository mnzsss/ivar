//! The local activation pointer and receipts, format 1. Shared by planning
//! and the activation transaction.

use std::collections::BTreeSet;

use camino::{Utf8Path, Utf8PathBuf};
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

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Active {
    pub repo_identity: String,
    pub oid: String,
    pub receipt_id: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pointer {
    pub schema: u32,
    pub transaction_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub active: Option<Active>,
}

/// The active installation: the pointer and the receipt it names.
#[derive(Debug)]
pub struct Installed {
    pub transaction_id: String,
    pub receipt: Receipt,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Descriptor {
    Missing {},
    File { sha256: String },
    Link { target: String },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawTarget {
    pub provider: Provider,
    pub kind: Kind,
    #[serde(deserialize_with = "Option::deserialize")]
    pub skill_id: Option<String>,
    pub path: Utf8PathBuf,
    pub before: Descriptor,
    pub after: Descriptor,
    pub file_before: Descriptor,
    pub file_after: Descriptor,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Recorded {
    Apply,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RawReceipt {
    pub schema: u32,
    pub receipt_id: String,
    pub repo_identity: String,
    pub oid: String,
    #[serde(deserialize_with = "Option::deserialize")]
    pub prior_receipt_id: Option<String>,
    pub operation: Recorded,
    pub targets: Vec<RawTarget>,
}

pub(crate) fn conflict(what: &str) -> Failure {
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

pub(super) fn is_oid(text: &str) -> bool {
    is_hex(text, 40) || is_hex(text, 64)
}

pub(crate) fn is_receipt_id(text: &str) -> bool {
    uuid::Uuid::parse_str(text).is_ok_and(|id| {
        id.get_variant() == uuid::Variant::RFC4122
            && id.get_version_num() == 4
            && id.hyphenated().to_string() == text
    })
}

/// Read a regular, confined state file; `None` when it is absent.
pub(crate) fn state_file(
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
        if meta.permissions().mode() & 0o7777 != 0o600 {
            return Err(conflict("a protected image does not have mode 0600"));
        }
    }
    fs::read_bytes(&layout.root().join(relative)).map_err(|_| unsafe_file())
}

/// Read the active installation. `None` when nothing was ever activated, or
/// the pointer says nothing is.
///
/// # Errors
///
/// Refuses any present state that cannot be verified completely; it is never
/// taken for a first adoption.
pub fn read_installed(layout: &GlobalLayout) -> Result<Option<Installed>, Failure> {
    let Some(pointer) = read_active(layout)? else {
        return Ok(None);
    };
    installed(layout, &pointer)
}

pub(crate) fn installed(
    layout: &GlobalLayout,
    pointer: &Pointer,
) -> Result<Option<Installed>, Failure> {
    let Some(active) = &pointer.active else {
        return Ok(None);
    };
    let receipt = read_receipt(layout, &active.receipt_id)?;
    if receipt.repo_identity != active.repo_identity || receipt.oid != active.oid {
        return Err(conflict("the receipt does not match the active pointer"));
    }
    Ok(Some(Installed {
        transaction_id: pointer.transaction_id.clone(),
        receipt,
    }))
}

pub(crate) fn read_active(layout: &GlobalLayout) -> Result<Option<Pointer>, Failure> {
    let Some(bytes) = state_file(layout, "profile/active.json", false)? else {
        return Ok(None);
    };
    let pointer: Pointer =
        serde_json::from_slice(&bytes).map_err(|_| conflict("invalid active pointer"))?;
    if pointer.schema != 1 {
        return Err(conflict("unknown active pointer schema"));
    }
    if pointer.active.as_ref().is_some_and(|a| {
        !is_identity(&a.repo_identity) || !is_oid(&a.oid) || !is_receipt_id(&a.receipt_id)
    }) {
        return Err(conflict("invalid active pointer fields"));
    }
    Ok(Some(pointer))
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
            // By path component, as the plan sorts: as text, `.claude-work/`
            // comes before `.claude/`.
            fn order(t: &ReceiptTarget) -> (&Utf8Path, Provider, Kind, Option<&str>) {
                (&t.path, t.provider, t.kind, t.skill_id.as_deref())
            }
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
