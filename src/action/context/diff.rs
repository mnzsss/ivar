//! `ivar context diff`: what changed between two snapshots.

use std::io;

use serde::Serialize;

use crate::action::{Ctx, discover_hall};
use crate::domain::context::{Record, TokenRange, diff};
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::store::memory::context::{self as store, Header};
use crate::store::memory::db::{ReadOnlyOpen, open_current_read_only};

use super::inspect::short;
use super::snapshot::outdated_store;

/// The schema name of `--json`.
pub const SCHEMA: &str = "ivar.context.diff/1";

#[derive(Debug, Clone)]
pub struct DiffInput {
    /// A snapshot name, or the id of a session for its automatic snapshot.
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiffReport {
    pub schema: &'static str,
    pub before: Side,
    pub after: Side,
    pub added: Vec<Row>,
    pub removed: Vec<Row>,
    pub changed: Vec<ChangeRow>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Side {
    pub snapshot: String,
    pub created_at: String,
    pub model: String,
    pub sources: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub id: String,
    pub part: String,
    pub class: String,
    pub scope: String,
    pub hash: String,
    pub bytes: u64,
    pub tokens: Tokens,
    pub method: String,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Tokens {
    pub min: u64,
    pub max: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ChangeRow {
    pub before: Row,
    pub after: Row,
    /// `comparable` or `incomparable`: the two methods or factors differ and
    /// the old content has no count on the new basis.
    pub tokens: &'static str,
}

fn tokens(range: TokenRange) -> Tokens {
    Tokens {
        min: range.min,
        max: range.max,
    }
}

fn row(r: &Record) -> Row {
    Row {
        id: r.id.clone(),
        part: r.part.clone(),
        class: r.class.clone(),
        scope: r.scope.clone(),
        hash: short(&r.hash),
        bytes: r.bytes,
        tokens: tokens(r.tokens),
        method: r.basis.clone(),
    }
}

fn side(reference: &str, header: &Header, records: &[Record]) -> Side {
    let counted = || records.iter().filter(|r| r.counted);
    Side {
        snapshot: reference.to_owned(),
        created_at: header.created_at.clone(),
        model: header.model.clone(),
        sources: counted().count(),
        bytes: counted().map(|r| r.bytes).sum(),
    }
}

/// Compare two snapshots. Read-only.
pub fn run(ctx: &Ctx, input: &DiffInput) -> Outcome<DiffReport> {
    let layout = discover_hall(ctx)?;
    let path = layout.memory_db();
    let unknown = |name: &str| {
        Failure::blocked(
            "context.unknown_snapshot",
            format!("there is no snapshot `{name}`"),
        )
    };
    if !path.exists() {
        return Err(unknown(&input.before));
    }
    let failed =
        |e: &dyn std::fmt::Display| Failure::failed("context.snapshot_failed", e.to_string());
    let conn = match open_current_read_only(path.as_std_path()).map_err(|e| failed(&e))? {
        ReadOnlyOpen::Current(conn) => conn,
        ReadOnlyOpen::Outdated { found, current } => return Err(outdated_store(found, current)),
    };
    let load = |name: &str| {
        store::load(&conn, name)
            .map_err(|e| failed(&e))?
            .ok_or_else(|| unknown(name))
    };
    let (old_header, old) = load(&input.before)?;
    let (new_header, new) = load(&input.after)?;
    let found = diff(&old, &new, |hash, basis| {
        store::tokens_for(&conn, hash, basis).ok().flatten()
    });
    let changed = found
        .changed
        .iter()
        .map(|c| {
            let mut before = row(&c.before);
            if let Some(range) = c.before_tokens {
                before.tokens = tokens(range);
                before.method.clone_from(&c.after.basis);
            }
            ChangeRow {
                before,
                after: row(&c.after),
                tokens: if c.before_tokens.is_some() {
                    "comparable"
                } else {
                    "incomparable"
                },
            }
        })
        .collect();
    Ok(Report::new(DiffReport {
        schema: SCHEMA,
        before: side(&input.before, &old_header, &old),
        after: side(&input.after, &new_header, &new),
        added: found.added.iter().map(row).collect(),
        removed: found.removed.iter().map(row).collect(),
        changed,
    }))
}

impl WriteHuman for DiffReport {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        for (label, side) in [("From", &self.before), ("To", &self.after)] {
            writeln!(
                w,
                "{label} {} ({}, model {}): {} sources, {} bytes",
                side.snapshot, side.created_at, side.model, side.sources, side.bytes
            )?;
        }
        if self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty() {
            return writeln!(w, "No differences.");
        }
        for (label, rows) in [("Added", &self.added), ("Removed", &self.removed)] {
            for r in rows {
                writeln!(
                    w,
                    "{label}: {} [{}] {} bytes, {}-{} tokens ({}), scope {}",
                    r.id, r.part, r.bytes, r.tokens.min, r.tokens.max, r.method, r.scope
                )?;
            }
        }
        for c in &self.changed {
            let (a, b) = (&c.before, &c.after);
            let tokens = if c.tokens == "comparable" {
                format!(
                    "{}-{} -> {}-{} tokens",
                    a.tokens.min, a.tokens.max, b.tokens.min, b.tokens.max
                )
            } else {
                format!("tokens incomparable ({} vs {})", a.method, b.method)
            };
            write!(
                w,
                "Changed: {} [{}] {} -> {} bytes, {tokens}",
                b.id, b.part, a.bytes, b.bytes
            )?;
            if a.scope != b.scope {
                write!(w, ", scope {} -> {}", a.scope, b.scope)?;
            }
            writeln!(w)?;
        }
        Ok(())
    }
}
