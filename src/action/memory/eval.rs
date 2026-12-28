//! `ivar memory eval`: measure retrieval quality against hand-labelled queries.
//!
//! `sample` exports queries from the usage log; a human fills in `expected`.
//! `run` ranks each labelled query with the same page ranking as `ivar memory
//! query` and scores it. It never records usage.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::action::memory::drain::epoch_secs_now;
use crate::action::memory::query::{MAX_LIMIT, QueryInput, indexed_pages, search};
use crate::action::{Ctx, discover_hall};
use crate::domain::memory_rank::asks_for_everything;
use crate::domain::session::rfc3339_now;
use crate::error::{Failure, Outcome, Report, Warning, WriteHuman};
use crate::store::layout::Layout;
use crate::store::memory::db::{ReadOnlyOpen, open_current_read_only};

/// One line of the label file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Label {
    pub query: String,
    #[serde(default)]
    pub expected: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SampleOutcome {
    pub out: Option<PathBuf>,
    pub queries: Vec<Label>,
}

impl WriteHuman for SampleOutcome {
    fn write_human(&self, w: &mut impl std::io::Write) -> std::io::Result<()> {
        match &self.out {
            Some(path) => writeln!(
                w,
                "wrote {} queries to {}",
                self.queries.len(),
                path.display()
            ),
            None => {
                for label in &self.queries {
                    writeln!(w, "{}", jsonl(label))?;
                }
                Ok(())
            }
        }
    }
}

#[allow(clippy::expect_used)]
fn jsonl(label: &Label) -> String {
    serde_json::to_string(label).expect("a Label of plain strings always serializes")
}

/// # Errors
///
/// When no hall or memory database is found, it cannot be read, or `out` cannot be written.
pub fn sample(ctx: &Ctx, days: u64, limit: usize, out: Option<PathBuf>) -> Outcome<SampleOutcome> {
    let layout = discover_hall(ctx)?;
    let path = layout.memory_db();
    let conn = match open_current_read_only(path.as_std_path()) {
        Ok(ReadOnlyOpen::Current(conn)) => conn,
        Ok(ReadOnlyOpen::Outdated { found, current }) => {
            return Err(crate::action::memory::review::outdated(found, current));
        }
        Err(error) => {
            return Err(Failure::failed(
                "memory.eval_unreadable",
                format!("could not read `{path}`: {error}"),
            ));
        }
    };
    let since = i64::try_from(epoch_secs_now().saturating_sub(days.saturating_mul(86_400)))
        .unwrap_or(i64::MAX);
    let read_failed = |e: rusqlite::Error| Failure::failed("memory.read_failed", e.to_string());
    let mut stmt = conn
        .prepare(
            "SELECT query FROM memory_usage
              WHERE source != 'hook' AND ts >= ?1 AND query IS NOT NULL
              GROUP BY query ORDER BY max(ts) DESC, query",
        )
        .map_err(read_failed)?;
    let queries = stmt
        .query_map([since], |row| row.get::<_, String>(0))
        .map_err(read_failed)?
        // A list request has no ranking to score, and must not take a slot of `limit`.
        .filter(|row| !matches!(row, Ok(query) if asks_for_everything(query)))
        .take(limit)
        .map(|row| {
            row.map(|query| Label {
                query,
                expected: Vec::new(),
            })
        })
        .collect::<Result<Vec<_>, _>>()
        .map_err(read_failed)?;
    if let Some(file) = &out {
        let text: String = queries.iter().map(|l| jsonl(l) + "\n").collect();
        std::fs::File::create(file)
            .and_then(|mut f| f.write_all(text.as_bytes()))
            .map_err(|e| {
                Failure::failed(
                    "memory.eval_write_failed",
                    format!("could not write `{}`: {e}", file.display()),
                )
            })?;
    }
    Ok(Report::new(SampleOutcome { out, queries }))
}

#[derive(Debug, Clone, Serialize)]
pub struct QueryScore {
    pub query: String,
    pub expected: Vec<String>,
    /// Expected pages that no longer exist or have expired; left out of the scores.
    pub missing: Vec<String>,
    pub returned: Vec<String>,
    pub hit: bool,
    pub recall: f64,
    pub reciprocal_rank: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Aggregate {
    pub hit_rate: f64,
    pub recall: f64,
    pub mrr: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct EvalOutcome {
    pub k: usize,
    pub scored: usize,
    /// Lines with an empty `expected`.
    pub skipped_unlabelled: usize,
    /// Lines whose expected pages all no longer exist or have expired.
    pub skipped_unresolvable: usize,
    pub aggregate: Aggregate,
    pub queries: Vec<QueryScore>,
}

impl WriteHuman for EvalOutcome {
    fn write_human(&self, w: &mut impl std::io::Write) -> std::io::Result<()> {
        let k = self.k;
        for q in &self.queries {
            writeln!(
                w,
                "{} hit@{k}={} recall@{k}={:.3} rr@{k}={:.3}",
                q.query,
                u8::from(q.hit),
                q.recall,
                q.reciprocal_rank
            )?;
        }
        writeln!(
            w,
            "scored {} queries (skipped {} unlabelled, {} unresolvable)",
            self.scored, self.skipped_unlabelled, self.skipped_unresolvable
        )?;
        writeln!(
            w,
            "hit@{k}={:.3} recall@{k}={:.3} MRR@{k}={:.3}",
            self.aggregate.hit_rate, self.aggregate.recall, self.aggregate.mrr
        )
    }
}

fn read_labels(file: &Path) -> Result<Vec<Label>, Failure> {
    let text = std::fs::read_to_string(file).map_err(|e| {
        Failure::failed(
            "memory.eval_unreadable",
            format!("could not read `{}`: {e}", file.display()),
        )
    })?;
    text.lines()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .map(|(index, line)| {
            serde_json::from_str::<Label>(line).map_err(|e| {
                Failure::failed(
                    "memory.eval_bad_label",
                    format!("{}:{}: {e}", file.display(), index + 1),
                )
            })
        })
        .collect()
}

#[allow(clippy::cast_precision_loss)]
fn mean(values: impl Iterator<Item = f64>, count: usize) -> f64 {
    if count == 0 {
        0.0
    } else {
        values.sum::<f64>() / count as f64
    }
}

/// Looks up each expected path: `Some(true)` when live, `Some(false)` when
/// expired, `None` when absent.
fn page_state(
    conn: &rusqlite::Connection,
    path: &str,
    now: &str,
) -> rusqlite::Result<Option<bool>> {
    use rusqlite::OptionalExtension as _;
    conn.query_row(
        "SELECT expires_at IS NULL OR expires_at >= ?2 FROM pages WHERE path = ?1",
        rusqlite::params![path, now],
        |row| row.get::<_, bool>(0),
    )
    .optional()
}

/// Scores one query, or `None` when none of its expected pages is live.
fn score(
    conn: &rusqlite::Connection,
    label: Label,
    returned: Vec<String>,
    k: usize,
    now: &str,
    warned: &mut BTreeSet<String>,
    warnings: &mut Vec<Warning>,
) -> Result<Option<QueryScore>, Failure> {
    let mut live = BTreeSet::new();
    let mut missing = Vec::new();
    for path in &label.expected {
        let state = page_state(conn, path, now)
            .map_err(|e| Failure::failed("memory.read_failed", e.to_string()))?;
        if state == Some(true) {
            live.insert(path.clone());
            continue;
        }
        if warned.insert(path.clone()) {
            let what = if state.is_none() {
                format!("expected page `{path}` does not exist")
            } else {
                format!("expected page `{path}` has expired and is never returned")
            };
            warnings.push(Warning::new("memory.eval_page_missing", path.clone(), what));
        }
        missing.push(path.clone());
    }
    if live.is_empty() {
        return Ok(None);
    }
    let top: Vec<String> = returned.into_iter().take(k).collect();
    let in_top = top.iter().filter(|p| live.contains(*p)).count();
    let first = top.iter().position(|p| live.contains(p));
    #[allow(clippy::cast_precision_loss)]
    Ok(Some(QueryScore {
        query: label.query,
        expected: label.expected,
        missing,
        returned: top,
        hit: in_top > 0,
        recall: in_top as f64 / live.len() as f64,
        reciprocal_rank: first.map_or(0.0, |i| 1.0 / (i + 1) as f64),
    }))
}

fn open_index(layout: &Layout) -> Result<rusqlite::Connection, Failure> {
    let db_path = layout.memory_db();
    match open_current_read_only(db_path.as_std_path()) {
        Ok(ReadOnlyOpen::Current(conn)) => Ok(conn),
        Ok(ReadOnlyOpen::Outdated { found, current }) => {
            Err(crate::action::memory::review::outdated(found, current))
        }
        Err(error) => Err(Failure::failed(
            "memory.db_unavailable",
            format!("could not read `{db_path}`: {error}"),
        )),
    }
}

/// Scores are cut at `k` (hit@k, recall@k, MRR@k): a first relevant page past
/// rank `k` counts as a miss with a reciprocal rank of 0.
///
/// # Errors
///
/// When no hall is found, the label file is unreadable or malformed, or the index cannot be read.
pub fn run(ctx: &Ctx, file: &Path, k: usize, read_only: bool) -> Outcome<EvalOutcome> {
    let layout = discover_hall(ctx)?;
    let k = k.clamp(1, MAX_LIMIT);
    let labels = read_labels(file)?;
    let mut warnings: Vec<Warning> = Vec::new();
    let mut unlabelled = 0;
    // Read-only measures the indexed version of edited pages. Staleness is expected
    // in this mode and documented in the help, so it does not add a warning.
    let mut indexed = read_only.then(|| open_index(&layout)).transpose()?;
    // Keep the same SQLite snapshot for ranking and expected-page checks.
    let snapshot = indexed
        .as_mut()
        .map(rusqlite::Connection::transaction)
        .transpose()
        .map_err(|e| Failure::failed("memory.read_failed", e.to_string()))?;
    // Normal searches can refresh the index, so open their scoring connection afterwards.
    let mut ranked = Vec::new();
    for label in labels {
        if label.expected.is_empty() {
            unlabelled += 1;
            continue;
        }
        let input = QueryInput {
            text: label.query.clone(),
            kinds: Vec::new(),
            tier: None,
            tag: None,
            limit: MAX_LIMIT,
            include_expired: false,
            explain: false,
        };
        let pages = if let Some(conn) = snapshot.as_deref() {
            indexed_pages(conn, &input)?
        } else {
            let report = search(&layout, &input)?;
            for w in report.warnings {
                if !warnings
                    .iter()
                    .any(|x| x.code == w.code && x.subject == w.subject && x.what == w.what)
                {
                    warnings.push(w);
                }
            }
            report.value.pages
        };
        let returned = pages.into_iter().map(|h| h.path).collect();
        ranked.push((label, returned));
    }
    let mut scores = Vec::new();
    let mut unresolvable = 0;
    if !ranked.is_empty() {
        let scoring_index;
        let conn = match snapshot.as_deref() {
            Some(conn) => conn,
            None => {
                scoring_index = open_index(&layout)?;
                &scoring_index
            }
        };
        let now = rfc3339_now();
        let mut warned = BTreeSet::new();
        for (label, returned) in ranked {
            match score(conn, label, returned, k, &now, &mut warned, &mut warnings)? {
                Some(score) => scores.push(score),
                None => unresolvable += 1,
            }
        }
    }
    let n = scores.len();
    let aggregate = Aggregate {
        hit_rate: mean(scores.iter().map(|s| f64::from(u8::from(s.hit))), n),
        recall: mean(scores.iter().map(|s| s.recall), n),
        mrr: mean(scores.iter().map(|s| s.reciprocal_rank), n),
    };
    Ok(Report::with_warnings(
        EvalOutcome {
            k,
            scored: n,
            skipped_unlabelled: unlabelled,
            skipped_unresolvable: unresolvable,
            aggregate,
            queries: scores,
        },
        warnings,
    ))
}
