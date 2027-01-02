//! Local proposal review records, independent of memory pages and indexing.

use std::io::{self, Read};

use camino::Utf8Path;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{confine, to_text};
use crate::action::read_manifest;
use crate::domain::feature::Feature;
use crate::domain::name::{FeatureName, RepoName};
use crate::infra::{fs, hash};
use crate::store::layout::Layout;
use crate::store::memory::page_source::open_page;

const SCHEMA: &str = "ivar.memory.learning-review/1";
const MAX_DRAFT: usize = 16 * 1024;
// JSON escapes may expand each byte, in addition to the record metadata.
const MAX_RECORD: u64 = 110 * 1024;

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Status {
    Pending,
    Accepted,
    Rejected,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case", tag = "operation", deny_unknown_fields)]
enum Operation {
    Lookup {},
    Stage { draft: String },
    Decide { verdict: Decision },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Decision {
    Accepted,
    Rejected,
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Key {
    snapshot_id: String,
    review_scope: String,
    target: String,
}

impl Key {
    fn id(&self) -> Result<String, String> {
        let bytes = serde_json::to_vec(&(&self.snapshot_id, &self.review_scope, &self.target))
            .map_err(|error| error.to_string())?;
        Ok(hash::bytes(&bytes))
    }

    fn validate(&self, layout: &Layout) -> Result<(), String> {
        if self.snapshot_id.len() != 64
            || !self
                .snapshot_id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err("snapshot_id must be 64 lowercase hexadecimal characters".into());
        }
        if self.target.len() > 512
            || self.target.contains('\\')
            || self.target.chars().any(char::is_control)
            || self
                .target
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(
                "target must be a normalized hall-relative label of at most 512 bytes".into(),
            );
        }
        match self.review_scope.split_once(':') {
            None if self.review_scope == "hall" => Ok(()),
            Some(("repo", name)) => {
                let repo = RepoName::new(name).map_err(|error| error.to_string())?;
                let manifest = read_manifest(layout).map_err(|failure| failure.what)?;
                if manifest.repos().iter().any(|item| item.name() == &repo) {
                    Ok(())
                } else {
                    Err("review_scope names an unknown repository".into())
                }
            }
            Some(("feature", name)) => {
                let feature = FeatureName::new(name).map_err(|error| error.to_string())?;
                Feature::read_only(layout, &feature)
                    .map_err(|failure| failure.what)?
                    .ok_or("review_scope names an unknown feature")?;
                Ok(())
            }
            _ => Err("review_scope must be hall, repo:<name> or feature:<name>".into()),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Record {
    schema: String,
    #[serde(flatten)]
    key: Key,
    proposal_id: String,
    status: Status,
    draft: String,
}

impl Record {
    fn response(&self) -> Result<String, String> {
        to_text(
            &json!({"proposal_id": self.proposal_id, "status": self.status, "draft": self.draft}),
        )
    }

    fn write(&self, path: &Utf8Path) -> Result<String, String> {
        let bytes = serde_json::to_vec(self).map_err(|error| error.to_string())?;
        fs::write_sensitive_atomic(path, &bytes).map_err(|error| error.to_string())?;
        self.response()
    }
}

pub(super) fn definition() -> Value {
    json!({
        "name": "memory_learning_review",
        "description": "Look up, stage or record the user verdict for a local learning proposal. Stage only a concise proposal without raw transcripts. This tool never applies a proposal.",
        "inputSchema": {
            "type": "object",
            "additionalProperties": false,
            "required": ["operation", "snapshot_id", "review_scope", "target"],
            "properties": {
                "operation": {"type": "string", "enum": ["lookup", "stage", "decide"]},
                "snapshot_id": {"type": "string", "pattern": "^[0-9a-f]{64}$"},
                "review_scope": {"type": "string", "description": "hall, repo:<name> or feature:<name>"},
                "target": {"type": "string", "description": "Normalized hall-relative destination label (512 UTF-8 bytes maximum)"},
                "draft": {"type": "string", "description": "Required only for stage (16 KiB maximum)"},
                "verdict": {"type": "string", "enum": ["accepted", "rejected"], "description": "Required only for decide"}
            }
        }
    })
}

fn read(root: &Utf8Path, path: &Utf8Path, key: &Key, id: &str) -> Result<Option<Record>, String> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
        Ok(meta) if meta.is_file() && meta.len() <= MAX_RECORD => {}
        Ok(_) => return Err("invalid learning review file".into()),
    }
    let rel = path.strip_prefix(root).map_err(|error| error.to_string())?;
    let (file, _) = open_page(root, rel.as_str()).ok_or("invalid learning review path")?;
    let mut bytes = Vec::new();
    file.take(MAX_RECORD + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_RECORD {
        return Err("invalid learning review file".into());
    }
    let record: Record =
        serde_json::from_slice(&bytes).map_err(|_| "invalid learning review record")?;
    if record.schema != SCHEMA
        || &record.key != key
        || record.proposal_id != id
        || record.draft.len() > MAX_DRAFT
    {
        return Err("invalid learning review record".into());
    }
    Ok(Some(record))
}

pub(super) fn call(layout: &Layout, args: &Value) -> Result<String, String> {
    let mut fields = args
        .as_object()
        .ok_or("expected a review argument object")?
        .clone();
    let mut key_fields = serde_json::Map::new();
    for name in ["snapshot_id", "review_scope", "target"] {
        key_fields.insert(
            name.to_owned(),
            fields
                .remove(name)
                .ok_or_else(|| format!("missing {name}"))?,
        );
    }
    let key: Key =
        serde_json::from_value(Value::Object(key_fields)).map_err(|error| error.to_string())?;
    let operation: Operation =
        serde_json::from_value(Value::Object(fields)).map_err(|error| error.to_string())?;
    if matches!(&operation, Operation::Stage { draft } if draft.trim().is_empty() || draft.len() > MAX_DRAFT)
    {
        return Err("stage requires a nonempty draft of at most 16 KiB".into());
    }
    key.validate(layout)?;
    let id = key.id()?;
    let path = layout
        .memory_local_dir()
        .join("learning-review")
        .join(format!("{id}.json"));
    confine::refuse_symlinks(layout.root(), &path)?;
    let _lock = if matches!(operation, Operation::Lookup {}) {
        None
    } else {
        let lock_path = layout.memory_lock();
        confine::refuse_symlinks(layout.root(), &lock_path)?;
        if std::fs::symlink_metadata(&lock_path).is_ok_and(|meta| !meta.is_file()) {
            return Err("invalid local memory lock".into());
        }
        let lock = fs::lock_exclusive(&lock_path).map_err(|error| error.to_string())?;
        confine::refuse_symlinks(layout.root(), &path)?;
        Some(lock)
    };
    let record = read(layout.root(), &path, &key, &id)?;
    match (operation, record) {
        (Operation::Lookup {}, None) => {
            to_text(&json!({"proposal_id": id, "status": "missing", "draft": null}))
        }
        (Operation::Lookup {} | Operation::Stage { .. }, Some(record)) => record.response(),
        (Operation::Stage { draft }, None) => Record {
            schema: SCHEMA.to_owned(),
            key,
            proposal_id: id,
            status: Status::Pending,
            draft,
        }
        .write(&path),
        (Operation::Decide { verdict }, Some(mut record)) => {
            let status = match verdict {
                Decision::Accepted => Status::Accepted,
                Decision::Rejected => Status::Rejected,
            };
            if record.status == status {
                return record.response();
            }
            if record.status != Status::Pending {
                return Err("learning review verdict conflicts with the recorded verdict".into());
            }
            record.status = status;
            record.write(&path)
        }
        (Operation::Decide { .. }, None) => Err("learning review proposal is missing".into()),
    }
}
