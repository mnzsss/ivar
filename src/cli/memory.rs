//! CLI argument definitions for `ivar memory` subcommands.

use clap::Subcommand;

use crate::action::memory::review::Verdict;

/// `<path>=<verdict>`, split at the last `=` so a path may hold one.
fn parse_stale(raw: &str) -> Result<(String, Verdict), String> {
    let (path, verdict) = raw
        .rsplit_once('=')
        .ok_or_else(|| "expected `<path>=<verdict>`".to_owned())?;
    if path.is_empty() {
        return Err("the path before `=` is empty".to_owned());
    }
    let verdict = match verdict {
        "updated" => Verdict::Updated,
        "still_valid" => Verdict::StillValid,
        other => {
            return Err(format!(
                "verdict `{other}` is not `updated` or `still_valid`"
            ));
        }
    };
    Ok((path.to_owned(), verdict))
}

#[derive(Debug, Subcommand)]
pub enum MemoryCommand {
    /// Show the hall memory database: path, schema version, application id, size, observation counts per event, the capture spool, the last drain and the retention sweep. Drains the spool, consolidates and reindexes pages, so it writes under `.ivar/`.
    Status {
        /// Only read: take no lock, drain nothing, migrate, consolidate and reindex nothing, so it works where `.ivar/` is not writable. The spool is reported as pending (`drained: false`) and `pages.invalid` as not verified.
        #[arg(long)]
        read_only: bool,
    },
    /// Read committed evidence from up to 12 ended or idle conversations. Read-only.
    Evidence {
        /// Read one conversation by its exact native or ivar session ID, even if it is still open.
        #[arg(long, value_name = "ID")]
        session: Option<String>,
    },
    /// Delete the hall memory database after confirmation. Nothing else deletes it.
    Clean,
    /// Search the pages under docs/memory. When no page matches and no filter is set, retained observations answer instead.
    Query {
        /// Words to search for. Without them (or with blank text or `*`), list the pages that pass the filters: pinned first, then the most recently modified.
        text: Option<String>,
        /// Keep only pages of this kind (repeatable).
        #[arg(long)]
        kind: Vec<String>,
        /// Keep only pages of this tier: semantic, procedural, episodic or working.
        #[arg(long)]
        tier: Option<String>,
        /// Keep only pages carrying this exact tag.
        #[arg(long)]
        tag: Option<String>,
        /// Most results to return (at most 20).
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// Also return pages whose expires_at has passed.
        #[arg(long)]
        include_expired: bool,
        /// Show how each source ranked every result.
        #[arg(long)]
        explain: bool,
    },
    /// Rebuild the page index from docs/memory. Observations are not touched.
    Reindex,
    /// Rebuild the full-text indexes of the memory database (pages, observations, request fingerprints) and check the result. Deletes nothing; use it when `ivar doctor` reports `memory.fts_corrupt`. Holds the memory lock while it runs, which takes a few seconds on tens of thousands of observations and blocks capture and drain meanwhile. Exits non-zero when the database is still damaged afterwards.
    Repair,
    /// Check the pages under docs/memory against the page rules. Exits non-zero when any rule is broken.
    Lint,
    /// Show what a feature wrote to memory, its gaps and the pages its diff may have made stale, plus the last review. Drains the capture spool first, unless `--read-only`; `--confirm` records the review that `ivar feature deliver` requires, the way the memory_review MCP tool does.
    Review {
        /// Feature to review. Defaults to the session's feature.
        feature: Option<String>,
        /// Record the review as done, with the same checks as the memory_review MCP tool's `confirm`.
        #[arg(long, conflicts_with = "read_only")]
        confirm: bool,
        /// A verdict on a possibly stale page, `<path>=updated` or `<path>=still_valid` (repeatable). Needs `--confirm`.
        #[arg(long, value_name = "PATH=VERDICT", value_parser = parse_stale, requires = "confirm", conflicts_with = "read_only")]
        stale: Vec<(String, Verdict)>,
        /// Confirm a feature that wrote no page, and say why none was needed. Needs `--confirm`.
        #[arg(
            long,
            value_name = "REASON",
            requires = "confirm",
            conflicts_with = "read_only"
        )]
        not_required: Option<String>,
        /// Only read: take no lock, drain nothing and migrate nothing, so it works where `.ivar/` is not writable. Observations still in the capture spool are not counted, and a warning says so.
        #[arg(long)]
        read_only: bool,
    },
    /// Measure retrieval quality against a file of labelled queries.
    Eval {
        #[command(subcommand)]
        command: EvalCommand,
    },
    /// Open, list or cancel a handoff for the next session. Accepting one and messages are MCP-only.
    Handoff {
        #[command(subcommand)]
        command: HandoffCommand,
    },
    /// Record changed preference pages on the hall's remote for the guard.
    #[command(hide = true)]
    FetchPreferences,
    /// Record one session hook event into the capture spool. Always exits 0 and prints nothing.
    /// When a session with no feature ends, it also starts `ivar hall sync` in a process of its
    /// own, logging to `.ivar/hall-sync.log`, and does not wait for it; `auto_commit: false`
    /// in `ivar.json` turns that off.
    Capture {
        /// Provider whose hook payload arrives on stdin; without one nothing is recorded.
        #[arg(long)]
        provider: Option<String>,
    },
    /// Print the open handoffs and pending messages this session can see, for a session-start hook, and one line when the hall's sync is blocked. Always exits 0; prints nothing when there is nothing to show.
    Brief {
        /// Provider whose hook runs this; used when the session is outside `ivar session`.
        #[arg(long)]
        provider: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum EvalCommand {
    /// Export distinct queries from the usage log (never hook ones) as a JSONL label file: each line has `query` and an empty `expected`, for a human to fill with the paths of the relevant pages. Read-only.
    Sample {
        /// Only queries made in the last N days.
        #[arg(long, default_value_t = 30)]
        days: u64,
        /// Most queries to export, newest first.
        #[arg(long, default_value_t = 100)]
        limit: usize,
        /// Write the JSONL here instead of stdout.
        #[arg(long)]
        out: Option<std::path::PathBuf>,
    },
    /// Run each labelled query through the ranking `ivar memory query` uses and report hit@k, recall@k and MRR, per query and overall. Lines with an empty `expected` are skipped and counted. Records nothing in the usage log.
    Run {
        /// JSONL label file: `{"query": "...", "expected": ["docs/memory/..."]}` per line.
        file: std::path::PathBuf,
        /// How many top results count.
        #[arg(long, default_value_t = 3)]
        k: usize,
        /// Only read: take no lock, drain nothing, migrate, consolidate and reindex nothing, so it works where `.ivar/` is not writable. It measures the index as it is, even when a page changed since the last reindex.
        #[arg(long)]
        read_only: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum HandoffCommand {
    /// Open a handoff in this session's feature queue, or the hall's outside a feature.
    Begin {
        /// Where the work stopped, in markdown.
        #[arg(long)]
        summary: String,
        /// A task the next session should pick up (repeatable).
        #[arg(long = "pending")]
        pending: Vec<String>,
        /// A decision still open (repeatable).
        #[arg(long = "decision")]
        decision: Vec<String>,
        /// A file the work touched (repeatable).
        #[arg(long = "file")]
        file: Vec<String>,
        /// Open it in this feature's queue instead.
        #[arg(long)]
        feature: Option<String>,
        /// Open it in the hall queue.
        #[arg(long, conflicts_with = "feature")]
        hall: bool,
        /// Only sessions of this provider see it.
        #[arg(long)]
        to_provider: Option<String>,
        /// Only this ivar session sees it.
        #[arg(long, conflicts_with = "to_provider")]
        to_session: Option<String>,
        /// Open it on behalf of this ivar session, which becomes its owner.
        #[arg(long)]
        session: Option<String>,
    },
    /// List open handoffs. Read-only.
    List {
        /// Only this feature's queue.
        #[arg(long)]
        feature: Option<String>,
        /// Only the hall queue.
        #[arg(long, conflicts_with = "feature")]
        hall: bool,
    },
    /// Cancel an open handoff, whoever owns it.
    Cancel {
        /// The handoff id, as `list` shows it.
        id: String,
    },
}

#[cfg(test)]
#[path = "../../tests/unit/cli/memory.rs"]
mod tests;
