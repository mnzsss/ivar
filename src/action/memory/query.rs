//! `ivar memory query`: pages by reciprocal-rank fusion, observations as fallback. A query
//! with no words lists the pages instead.

use std::collections::BTreeMap;
use std::time::Duration;

use rusqlite::Connection;
use serde::Serialize;

use crate::action::memory::consolidate::consolidate_if_free;
use crate::action::memory::drain::epoch_secs_now;
use crate::action::memory::reindex;
use crate::action::{Ctx, discover_hall};
use crate::domain::memory_anchor::AnchorView;
use crate::domain::memory_page::{PageKind, Tier};
use crate::domain::memory_rank::{
    CANDIDATES, FOLLOW_UPS_PRIOR, FOLLOW_UPS_TAG, LINK_TAIL_START, NEIGHBOUR_SEEDS, PINNED_BONUS,
    asks_for_everything, fts_expression, query_names_follow_ups, rrf_contribution,
    tier_tie_break_weight,
};
use crate::domain::session::rfc3339_now;
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::store::layout::Layout;
use crate::store::memory::anchors;
use crate::store::memory::db::MemoryDb;
use crate::store::memory::observation_search;
use crate::store::memory::pages::{self, PageFilter, PageHit};
use crate::store::memory::retention::{SESSION_RETENTION_DAYS, cutoff_before};
use crate::store::memory::usage::{self, MemoryMiss, MemoryMissKind, QueryRecord};

pub(super) const MAX_LIMIT: usize = 20;
const ANCHORS_PER_HIT: usize = 3;

#[derive(Debug, Clone)]
pub struct QueryInput {
    pub text: String,
    pub kinds: Vec<String>,
    pub tier: Option<String>,
    pub tag: Option<String>,
    pub limit: usize,
    pub include_expired: bool,
    pub explain: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceRank {
    pub source: String,
    pub rank: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct QueryHit {
    pub path: String,
    pub kind: String,
    pub tier: String,
    pub title: String,
    pub snippet: String,
    pub pinned: bool,
    pub score: f64,
    pub sources: Vec<SourceRank>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub anchors: Vec<AnchorView>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ObservationHit {
    pub source_event: String,
    pub occurred_at: String,
    pub snippet: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct QueryOutcome {
    pub pages: Vec<QueryHit>,
    pub observations: Vec<ObservationHit>,
}

impl WriteHuman for QueryOutcome {
    fn write_human(&self, out: &mut impl std::io::Write) -> std::io::Result<()> {
        for hit in &self.pages {
            writeln!(
                out,
                "{} [{}/{}] {}",
                hit.path, hit.kind, hit.tier, hit.title
            )?;
            writeln!(out, "  {}", hit.snippet)?;
            if !hit.anchors.is_empty() {
                let listed: Vec<String> = hit
                    .anchors
                    .iter()
                    .map(|a| {
                        let symbol = a
                            .symbol
                            .as_deref()
                            .map(|s| format!("#{s}"))
                            .unwrap_or_default();
                        let broken = if a.broken { " (broken)" } else { "" };
                        format!("{}:{}{symbol}{broken}", a.repo, a.path)
                    })
                    .collect();
                writeln!(out, "  anchors: {}", listed.join(", "))?;
            }
        }
        for hit in &self.observations {
            writeln!(
                out,
                "{} {} {}",
                hit.occurred_at, hit.source_event, hit.snippet
            )?;
        }
        Ok(())
    }
}

struct Ranked {
    hit: PageHit,
    score: f64,
    sources: Vec<SourceRank>,
}

fn sqlite_failure(error: &rusqlite::Error) -> Failure {
    Failure::failed(
        "memory.query_failed",
        format!("could not search the memory pages: {error}"),
    )
}

fn parse_kinds(kinds: &[String]) -> Result<Vec<PageKind>, Failure> {
    kinds
        .iter()
        .map(|kind| {
            PageKind::parse(kind).ok_or_else(|| {
                Failure::failed("memory.kind_unknown", format!("unknown page kind `{kind}`"))
            })
        })
        .collect()
}

fn parse_tier(tier: Option<&str>) -> Result<Option<Tier>, Failure> {
    tier.map(|tier| {
        Tier::parse(tier).ok_or_else(|| {
            Failure::failed("memory.tier_unknown", format!("unknown page tier `{tier}`"))
        })
    })
    .transpose()
}

/// Appends the link neighbours the text search did not find. A link never scores a page it
/// did find.
fn add_link_tail(
    conn: &Connection,
    ranked: &mut BTreeMap<String, Ranked>,
    linked: Vec<String>,
    live_at: Option<&str>,
) -> rusqlite::Result<()> {
    for (index, path) in linked.into_iter().enumerate() {
        if ranked.contains_key(&path) {
            continue;
        }
        let Some(mut hit) = pages::page_by_path(conn, &path, None, live_at)? else {
            continue;
        };
        hit.snippet.clone_from(&hit.title);
        let rank = LINK_TAIL_START + index;
        ranked.insert(
            path,
            Ranked {
                hit,
                score: rrf_contribution(rank),
                sources: vec![SourceRank {
                    source: "links".into(),
                    rank,
                }],
            },
        );
    }
    Ok(())
}

fn query_terms(text: &str) -> Vec<String> {
    text.split_whitespace()
        .map(|t| {
            t.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '.' && c != '/')
                .to_lowercase()
        })
        .filter(|t| !t.is_empty())
        .collect()
}

/// The best durable matches and, apart from them, the best `session` matches: each group has
/// its own candidate limit, so neither crowds the other out.
fn text_hits(
    conn: &Connection,
    expression: &str,
    filter: &PageFilter,
) -> rusqlite::Result<Vec<Vec<PageHit>>> {
    let wanted = if filter.kinds.is_empty() {
        PageKind::ALL.to_vec()
    } else {
        filter.kinds.clone()
    };
    let (durable, session): (Vec<_>, Vec<_>) =
        wanted.into_iter().partition(|kind| kind.is_durable());
    [durable, session]
        .into_iter()
        // A filter with no kinds lets every kind through.
        .filter(|kinds| !kinds.is_empty())
        .map(|kinds| {
            let group = PageFilter {
                kinds,
                ..filter.clone()
            };
            pages::search_pages(conn, expression, &group, CANDIDATES)
        })
        .collect()
}

fn fuse(
    conn: &Connection,
    expression: &str,
    filter: &PageFilter,
    filtered: bool,
) -> rusqlite::Result<Vec<Ranked>> {
    let groups = text_hits(conn, expression, filter)?;
    let mut ranked: BTreeMap<String, Ranked> = BTreeMap::new();
    for (rank, hit) in groups.iter().flat_map(|group| group.iter().enumerate()) {
        ranked.insert(
            hit.path.clone(),
            Ranked {
                hit: hit.clone(),
                score: rrf_contribution(rank),
                sources: vec![SourceRank {
                    source: "fts".into(),
                    rank,
                }],
            },
        );
    }
    if filtered {
        return Ok(ranked.into_values().collect());
    }
    let live_at = (!filter.include_expired).then_some(filter.now.as_str());
    let mut best: Vec<&PageHit> = groups.iter().flatten().collect();
    best.sort_by(|a, b| a.fts_rank.total_cmp(&b.fts_rank));
    let seeds: Vec<String> = best
        .iter()
        .take(NEIGHBOUR_SEEDS)
        .map(|hit| hit.path.clone())
        .collect();
    let linked = pages::linked_paths(conn, &seeds)?;
    add_link_tail(conn, &mut ranked, linked, live_at)?;
    Ok(ranked.into_values().collect())
}

/// Orders hits by score, then tier, then path: the tier only separates equal scores.
fn sort_hits(hits: &mut [QueryHit]) {
    let weight =
        |hit: &QueryHit| tier_tie_break_weight(Tier::parse(&hit.tier).unwrap_or(Tier::Working));
    hits.sort_by(|a, b| {
        b.score
            .total_cmp(&a.score)
            .then_with(|| weight(b).total_cmp(&weight(a)))
            .then_with(|| a.path.cmp(&b.path))
    });
}

fn into_query_hit(ranked: Ranked, explain: bool, demote_follow_ups: bool) -> QueryHit {
    let Ranked {
        hit,
        score,
        sources,
    } = ranked;
    let pinned_bonus = if hit.pinned { PINNED_BONUS } else { 1.0 };
    let follow_ups_prior = if demote_follow_ups && hit.tags.iter().any(|tag| tag == FOLLOW_UPS_TAG)
    {
        FOLLOW_UPS_PRIOR
    } else {
        1.0
    };
    QueryHit {
        score: score * pinned_bonus * follow_ups_prior,
        path: hit.path,
        kind: hit.kind.as_str().to_owned(),
        tier: hit.tier.as_str().to_owned(),
        title: hit.title,
        snippet: hit.snippet,
        pinned: hit.pinned,
        sources: if explain { sources } else { Vec::new() },
        anchors: Vec::new(),
    }
}

/// # Errors
///
/// When no hall is found, a kind or tier is unknown, or the index cannot be read.
pub fn query(ctx: &Ctx, input: &QueryInput) -> Outcome<QueryOutcome> {
    let layout = discover_hall(ctx)?;
    query_in(
        &layout,
        input,
        &QueryOrigin {
            source: "cli",
            session: std::env::var("IVAR_SESSION_ID").ok(),
        },
    )
}

#[derive(Debug, Clone)]
pub struct QueryOrigin {
    pub source: &'static str,
    pub session: Option<String>,
}

/// # Errors
///
/// When a kind or tier is unknown, or the index cannot be read.
pub fn query_in(
    layout: &Layout,
    input: &QueryInput,
    origin: &QueryOrigin,
) -> Outcome<QueryOutcome> {
    let started = std::time::Instant::now();
    let outcome = search(layout, input);
    record_usage(
        layout,
        input,
        origin,
        outcome.as_ref().ok().map(|report| &report.value),
        started.elapsed(),
    );
    outcome
}

fn record_usage(
    layout: &Layout,
    input: &QueryInput,
    origin: &QueryOrigin,
    found: Option<&QueryOutcome>,
    took: Duration,
) {
    let Ok(conn) = rusqlite::Connection::open(layout.memory_db().as_std_path()) else {
        return;
    };
    // A busy database drops the row rather than delaying the answer.
    if conn.busy_timeout(Duration::from_millis(50)).is_err() {
        return;
    }
    let filters = serde_json::json!({ "kind": input.kinds, "tier": input.tier, "tag": input.tag })
        .to_string();
    let (pages, observations) = found.map_or((0, 0), |o| (o.pages.len(), o.observations.len()));
    let Ok(usage_id) = usage::record_query(
        &conn,
        &QueryRecord {
            source: origin.source.to_owned(),
            session: origin.session.clone(),
            query: input.text.clone(),
            filters: filters.clone(),
            page_count: pages,
            observation_count: observations,
            duration_ms: u64::try_from(took.as_millis()).unwrap_or(u64::MAX),
            error: found.is_none(),
        },
    ) else {
        return;
    };
    // An empty list is not a search that failed.
    if found.is_some() && pages == 0 && !asks_for_everything(&input.text) {
        let _ = usage::record_miss(
            &conn,
            &MemoryMiss {
                kind: MemoryMissKind::Empty,
                session: origin.session.clone(),
                query: Some(input.text.clone()),
                filters: Some(filters),
                pattern: None,
                usage_id: Some(usage_id),
                fallback: observations > 0,
            },
        );
    }
}

fn attach_anchors(layout: &Layout, db: &MemoryDb, pages: &mut [QueryHit]) {
    let attached = anchors::attach_graph(db.conn(), &layout.graph_db()).is_attached();
    for hit in pages {
        hit.anchors = anchors::anchors_for(db.conn(), &hit.path, attached, ANCHORS_PER_HIT)
            .unwrap_or_default();
    }
    if attached {
        anchors::detach_graph(db.conn());
    }
}

fn open_db(layout: &Layout) -> Result<MemoryDb, Failure> {
    MemoryDb::open(layout.memory_db().as_std_path())
        .map_err(|error| Failure::failed("memory.db_unavailable", error.to_string()))
}

struct Search {
    filter: PageFilter,
    expression: Option<String>,
    limit: usize,
    explain: bool,
    demote_follow_ups: bool,
}

impl Search {
    fn new(input: &QueryInput) -> Result<Self, Failure> {
        Ok(Self {
            filter: PageFilter {
                kinds: parse_kinds(&input.kinds)?,
                tier: parse_tier(input.tier.as_deref())?,
                tag: input.tag.clone(),
                include_expired: input.include_expired,
                now: rfc3339_now(),
            },
            expression: fts_expression(&input.text).filter(|_| !asks_for_everything(&input.text)),
            limit: input.limit.clamp(1, MAX_LIMIT),
            explain: input.explain,
            demote_follow_ups: !query_names_follow_ups(&query_terms(&input.text))
                && input.tag.as_deref() != Some(FOLLOW_UPS_TAG),
        })
    }

    fn filtered(&self) -> bool {
        !self.filter.kinds.is_empty() || self.filter.tier.is_some() || self.filter.tag.is_some()
    }

    fn pages(&self, conn: &Connection) -> rusqlite::Result<Vec<QueryHit>> {
        let Some(expression) = &self.expression else {
            return Ok(pages::list_pages(conn, &self.filter, self.limit)?
                .into_iter()
                .map(|hit| {
                    into_query_hit(
                        Ranked {
                            hit,
                            score: 0.0,
                            sources: Vec::new(),
                        },
                        false,
                        false,
                    )
                })
                .collect());
        };
        let (mut pages, mut sessions, mut link_only) = (Vec::new(), Vec::new(), Vec::new());
        for ranked in fuse(conn, expression, &self.filter, self.filtered())? {
            let from_fts = ranked.sources.iter().any(|s| s.source == "fts");
            let hit = into_query_hit(ranked, self.explain, self.demote_follow_ups);
            if !from_fts {
                link_only.push(hit);
            } else if hit.kind == PageKind::Session.as_str() {
                sessions.push(hit);
            } else {
                pages.push(hit);
            }
        }
        // Durable text hits, then session text hits, then link neighbours, whatever the pinned
        // bonus or follow-ups prior does.
        sort_hits(&mut pages);
        sort_hits(&mut sessions);
        sort_hits(&mut link_only);
        pages.append(&mut sessions);
        pages.append(&mut link_only);
        pages.truncate(self.limit);
        Ok(pages)
    }
}

pub(super) fn indexed_pages(
    conn: &Connection,
    input: &QueryInput,
) -> Result<Vec<QueryHit>, Failure> {
    Search::new(input)?
        .pages(conn)
        .map_err(|error| sqlite_failure(&error))
}

/// The ranking `query_in` answers with, without recording the query.
pub(super) fn search(layout: &Layout, input: &QueryInput) -> Outcome<QueryOutcome> {
    let search = Search::new(input)?;
    let _ = consolidate_if_free(layout, epoch_secs_now());
    let _ = reindex::refresh_if_free(layout);
    let db = open_db(layout)?;
    let mut pages = search
        .pages(db.conn())
        .map_err(|error| sqlite_failure(&error))?;
    attach_anchors(layout, &db, &mut pages);
    let observations = if let Some(expression) = &search.expression
        && pages.is_empty()
        && !search.filtered()
    {
        observation_search::search(
            &db,
            expression,
            search.limit,
            &cutoff_before(epoch_secs_now(), SESSION_RETENTION_DAYS),
        )
        .map_err(|error| sqlite_failure(&error))?
        .into_iter()
        .map(|found| ObservationHit {
            source_event: found.source_event,
            occurred_at: found.occurred_at,
            snippet: found.snippet,
        })
        .collect()
    } else {
        Vec::new()
    };
    Ok(Report::new(QueryOutcome {
        pages,
        observations,
    }))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/memory/query.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/memory/query_list.rs"]
mod list_tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/memory/query_rank.rs"]
mod rank_tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/memory/query_anchors.rs"]
mod anchor_tests;
