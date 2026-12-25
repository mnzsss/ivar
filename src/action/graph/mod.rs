pub mod affected;
pub mod clean;
pub mod compact;
pub mod complexity;
pub mod cross_repo;
mod db_path;
pub mod dead_code;
pub mod explore;
pub mod freshness;
pub mod hall_paths;
pub mod hierarchy;
pub mod index;
pub mod input;
pub mod layer;
pub mod mcp;
pub mod mcp_registration;
pub mod narrate;
pub mod outcome;
pub mod path;
pub mod provenance;
pub mod query;
pub mod reconcile;
pub mod session;
pub mod usage;
pub mod view;
pub mod viz;
pub mod watch;

use std::io;
use std::path::Path;

use camino::Utf8Path;

use crate::action::Ctx;
use crate::action::discover_hall;
use crate::action::read_manifest;
use crate::domain::graph::MissKind;
use crate::error::{Failure, Outcome, Report};
use crate::infra::progress::Progress;
use crate::store::graph::db::GraphDb;
use crate::store::graph::db::usage::MissFilter;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::memory::split::legacy_split_pending;

pub use affected::{AffectedError, find_affected_tests, is_test_file, parse_files_from_reader};
pub use clean::clean_cmd;
pub use compact::ToCompact;
pub use complexity::{ComplexityError, execute_complexity};
pub use cross_repo::{CrossRepoLinkOutcome, link_cross_repo_edges};
pub use db_path::graph_db_path;
pub(crate) use db_path::lock_index;
pub(crate) use db_path::split_failure;
pub use dead_code::{DeadCodeError, execute_dead_code};
pub use explore::{ExploreError, explore};
pub use hierarchy::{HierarchyError, execute_hierarchy};
pub use index::{HallIndex, IndexOutcome, index_hall, index_repo};
pub use input::*;
pub use mcp::run_mcp_server;
pub use outcome::*;
pub use path::{PathError, find_shortest_path};
pub use query::{
    CalleeInfo, CallerInfo, FileOutline, ImpactItem, ImpactResult, QueryError, SymbolLocation,
    find_symbols, get_callees, get_callers, get_file_outline, get_graph_stats, get_impact,
};
pub use usage::{ResultCount, record_usage};
pub use view::lifecycle::{ViewSession, execute_view_session, prepare_view_session};
pub use viz::{VizError, execute_viz};
fn open_graph_db(ctx: &Ctx) -> Result<GraphDb, Failure> {
    let layout = discover_hall(ctx)?;
    let db_path = graph_db_path(&layout)?;
    open_graph_db_at(ctx, &layout, &db_path)
}

/// Opens the graph at a path already resolved by [`graph_db_path`], so a
/// writer can take [`lock_index`] between the two without the split taking
/// `graph.lock` again in the same process.
fn open_graph_db_at(ctx: &Ctx, layout: &Layout, db_path: &Utf8Path) -> Result<GraphDb, Failure> {
    let db = GraphDb::open(db_path.as_std_path()).map_err(|err| {
        Failure::failed(
            "graph.db_open_failed",
            format!("Failed to open graph database at {db_path}: {err}"),
        )
    })?;
    let view = session::resolve_session_view(layout, &ctx.cwd)?;
    freshness::ensure_session_freshness(&db, layout, &view)?;
    Ok(db)
}

// 1. explore
pub fn explore_cmd(ctx: &Ctx, args: &ExploreInput) -> Outcome<ExploreOutcome> {
    let db = open_graph_db(ctx)?;
    let layout = discover_hall(ctx)?;
    // As in `graph_explore`, a worktree path in the query picks the tree. The
    // cwd alone cannot: the agent's own session wins over it.
    let scope = match mcp::scope_query(&db, &layout, Some(&ctx.cwd), &args.query) {
        mcp::Scoped::Run(scope) => scope,
        mcp::Scoped::Refused(answer) => {
            return Err(Failure::blocked("graph.worktree_unreadable", answer));
        }
    };
    let failed = |err: String| Failure::failed("graph.explore_failed", err);
    let _mounted = scope.mount(&db).map_err(failed)?;
    let result = explore::explore(
        &db,
        layout.root().as_std_path(),
        &scope.query,
        args.repo.as_deref(),
    )
    .map_err(|err| failed(err.to_string()))?;
    Ok(Report::new(ExploreOutcome {
        result,
        trees: scope.labels,
    }))
}

// 2. affected
pub fn affected_cmd(ctx: &Ctx, args: AffectedInput) -> Outcome<AffectedOutcome> {
    let db = open_graph_db(ctx)?;
    let layout = discover_hall(ctx).ok();
    let mut files = args.files;
    if args.stdin {
        let stdin = io::stdin();
        let stdin_files = parse_files_from_reader(stdin.lock());
        files.extend(stdin_files);
    }
    let max_depth = args.max_depth.unwrap_or(5);
    let root = layout.as_ref().map(|l| l.root().as_std_path());
    let result =
        affected::find_affected_tests_with_root(&db, root, &files, args.repo.as_deref(), max_depth)
            .map_err(|err| Failure::failed("graph.affected_failed", err.to_string()))?;
    Ok(Report::new(AffectedOutcome(result)))
}

// 3. path
pub fn path_cmd(ctx: &Ctx, args: &PathInput) -> Outcome<PathOutcome> {
    let db = open_graph_db(ctx)?;
    let max_hops = args.max_hops.unwrap_or(10);
    let result = path::find_shortest_path(&db, &args.from, &args.to, max_hops)
        .map_err(|err| Failure::failed("graph.path_failed", err.to_string()))?;
    Ok(Report::new(PathOutcome(result)))
}

// 4. find
pub fn find_cmd(ctx: &Ctx, args: FindInput) -> Outcome<FindOutcome> {
    let db = open_graph_db(ctx)?;
    let limit = args.limit.unwrap_or(20);
    let symbols = query::find_symbols(&db, &args.query, args.repo.as_deref(), limit)
        .map_err(|err| Failure::failed("graph.find_failed", err.to_string()))?;
    Ok(Report::new(FindOutcome {
        query: args.query,
        symbols,
    }))
}

// 5. callers
pub fn callers_cmd(ctx: &Ctx, args: CallersInput) -> Outcome<CallersOutcome> {
    let db = open_graph_db(ctx)?;
    let callers = query::get_callers(
        &db,
        &args.symbol,
        args.repo.as_deref(),
        args.cross_repo,
        args.min_confidence.unwrap_or(0.0),
    )
    .map_err(|err| Failure::failed("graph.callers_failed", err.to_string()))?;
    Ok(Report::new(CallersOutcome {
        symbol: args.symbol,
        callers,
    }))
}

// 6. callees
pub fn callees_cmd(ctx: &Ctx, args: &CalleesInput) -> Outcome<CalleesOutcome> {
    let db = open_graph_db(ctx)?;
    let callees = query::get_callees(&db, args.symbol_id)
        .map_err(|err| Failure::failed("graph.callees_failed", err.to_string()))?;
    Ok(Report::new(CalleesOutcome {
        symbol_id: args.symbol_id,
        callees,
    }))
}

// 7. file
pub fn file_cmd(ctx: &Ctx, args: &FileInput) -> Outcome<FileOutcome> {
    let db = open_graph_db(ctx)?;
    let outline = query::get_file_outline(&db, &args.repo, &args.path)
        .map_err(|err| Failure::failed("graph.file_failed", err.to_string()))?;
    Ok(Report::new(FileOutcome(outline)))
}

/// Incrementally reindexes the base repositories of a hall that already has a
/// graph database. Returns `None` when the hall never built one.
pub fn refresh_base_graph(
    layout: &Layout,
    manifest: &Manifest,
    progress: &dyn Progress,
) -> Result<Option<HallIndex>, Failure> {
    let split_pending =
        legacy_split_pending(layout).map_err(|error| split_failure(layout, error))?;
    if !layout.graph_db().exists() && !split_pending {
        return Ok(None);
    }
    let db_path = graph_db_path(layout)?;
    if !db_path.as_std_path().exists() {
        return Ok(None);
    }
    let _lock = lock_index(layout)?;
    let db = GraphDb::open(db_path.as_std_path()).map_err(|err| {
        Failure::failed(
            "graph.db_open_failed",
            format!("Failed to open graph database at {db_path}: {err}"),
        )
    })?;
    let hall = index::index_hall(&db, layout, manifest, false, progress);
    if hall
        .repos
        .iter()
        .any(|outcome| outcome.files_indexed > 0 || outcome.files_deleted > 0)
    {
        cross_repo::link_cross_repo_edges(&db)
            .map_err(|err| Failure::failed("graph.cross_repo_failed", err.to_string()))?;
    }
    Ok(Some(hall))
}

fn persist_hall_paths(
    layout: &Layout,
    mut manifest: Manifest,
    paths: &[String],
) -> Result<Manifest, Failure> {
    for raw in paths {
        let dir = hall_paths::validate_hall_path(layout, &manifest, raw)?;
        manifest = manifest.with_graph_path_added(&dir)?;
    }
    if !paths.is_empty() {
        Manifest::write(layout, &manifest)
            .map_err(|e| Failure::failed("manifest.write_failed", e.to_string()))?;
    }
    Ok(manifest)
}

// 8. index
pub fn index_cmd(ctx: &Ctx, args: IndexInput) -> Outcome<IndexBatchOutcome> {
    if args.repo.is_some() && !args.paths.is_empty() {
        return Err(Failure::blocked(
            "graph.index_conflict",
            "Cannot combine `--repo` with `--path`.",
        ));
    }
    let layout = discover_hall(ctx)?;
    let db_path = graph_db_path(&layout)?;
    let _lock = lock_index(&layout)?;
    let db = open_graph_db_at(ctx, &layout, &db_path)?;
    let manifest = persist_hall_paths(&layout, read_manifest(&layout)?, &args.paths)?;

    let hall = if let Some(target_repo) = args.repo {
        let repo_decl = manifest
            .repos()
            .iter()
            .find(|r| r.name().as_str() == target_repo)
            .ok_or_else(|| {
                Failure::blocked(
                    "repo.not_found",
                    format!("Repository `{target_repo}` not found in manifest"),
                )
            })?;
        let repo_path = layout.repo_worktree(repo_decl.name(), repo_decl.default_branch());
        if !Path::new(repo_path.as_std_path()).exists() {
            return Err(Failure::blocked(
                "repo.worktree_missing",
                format!(
                    "Repository worktree does not exist at `{repo_path}`. Run `ivar sync` first."
                ),
            ));
        }
        let outcome = index::index_repo(
            &db,
            repo_decl.name().as_str(),
            repo_path.as_std_path(),
            args.full,
            ctx.progress(),
        )
        .map_err(|err| Failure::failed("graph.index_failed", err.to_string()))?;
        HallIndex {
            repos: vec![outcome],
            ..Default::default()
        }
    } else if args.paths.is_empty() {
        index::index_hall(&db, &layout, &manifest, args.full, ctx.progress())
    } else {
        let mut hall = HallIndex::default();
        index::index_hall_paths(
            &db,
            &layout,
            &manifest,
            args.full,
            ctx.progress(),
            &mut hall,
        );
        hall
    };

    // Relink only after the graph changed; dirty unsupported files must remain a no-op.
    let should_link = hall
        .repos
        .iter()
        .any(|outcome| outcome.files_indexed > 0 || outcome.files_deleted > 0);
    let cross_edges_linked = if should_link {
        let cross_edges = cross_repo::link_cross_repo_edges(&db)
            .map_err(|err| Failure::failed("graph.cross_repo_failed", err.to_string()))?;
        cross_edges.total_linked
    } else {
        0
    };

    let (mcp_registration, warning) = if args.register_mcp {
        mcp_registration::register_graph_mcp(&layout, &manifest)
    } else {
        (McpRegistration::Skipped, None)
    };

    let mut warnings: Vec<crate::error::Warning> = warning.into_iter().collect();
    if let Some(reason) = &hall.reconcile_failed {
        warnings.push(crate::error::Warning::new(
            "graph.reconcile_failed",
            "graph",
            format!("stale state was not reconciled: {reason}"),
        ));
    }
    if let Some(reason) = &hall.removed.skipped {
        warnings.push(crate::error::Warning::new(
            "graph.reconcile_skipped",
            "graph",
            reason.clone(),
        ));
    }
    Ok(Report::with_warnings(
        IndexBatchOutcome {
            repos: hall.repos,
            repos_failed: hall.repos_failed,
            cross_edges_linked,
            mcp_registration,
            next_command: (mcp_registration == McpRegistration::Registered).then_some("ivar sync"),
            removed: hall.removed,
        },
        warnings,
    ))
}

// 9. stats
pub fn stats_cmd(ctx: &Ctx) -> Outcome<StatsOutcome> {
    let layout = discover_hall(ctx)?;
    let manifest = read_manifest(&layout)?;
    let db = open_graph_db(ctx)?;
    let _ = db.prune(MISS_RETENTION_DAYS);
    let mut stats = query::get_graph_stats(&db)
        .map_err(|err| Failure::failed("graph.stats_failed", err.to_string()))?;
    stats.hall_paths = db
        .hall_path_stats(manifest.graph_paths())
        .map_err(|err| Failure::failed("graph.stats_failed", err.to_string()))?;
    Ok(Report::new(StatsOutcome(stats)))
}

pub(crate) const MISS_RETENTION_DAYS: i64 = 30;

fn parse_since(raw: &str, now: i64) -> Result<i64, Failure> {
    let invalid = || {
        Failure::blocked(
            "graph.since_invalid",
            format!("invalid --since value `{raw}`: use a Unix timestamp, or `Nm`/`Nh`/`Nd`"),
        )
    };
    let unsigned = |digits: &str| {
        if digits.bytes().all(|b| b.is_ascii_digit()) {
            digits.parse::<u64>().ok()
        } else {
            None
        }
    };
    let to_i64 = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    if let Some(ts) = unsigned(raw) {
        return Ok(to_i64(ts));
    }
    let (digits, unit_secs) = [("m", 60), ("h", 3_600), ("d", 86_400)]
        .into_iter()
        .find_map(|(suffix, secs)| raw.strip_suffix(suffix).map(|digits| (digits, secs)))
        .ok_or_else(invalid)?;
    let n = unsigned(digits).ok_or_else(invalid)?;
    Ok(now.saturating_sub(to_i64(n).saturating_mul(unit_secs)))
}

pub fn misses_cmd(ctx: &Ctx, input: &MissesInput) -> Outcome<MissesOutcome> {
    let kind = input
        .kind
        .as_deref()
        .map(str::parse::<MissKind>)
        .transpose()
        .map_err(|err| Failure::blocked("graph.kind_invalid", err.to_string()))?;
    let since = input
        .since
        .as_deref()
        .map(|raw| parse_since(raw, crate::store::graph::db::types::now_timestamp()))
        .transpose()?;
    let db = open_graph_db(ctx)?;
    let _ = db.prune(MISS_RETENTION_DAYS);
    let misses = db
        .list_misses(&MissFilter {
            kind,
            since,
            limit: input.limit,
        })
        .map_err(|err| Failure::failed("graph.misses_failed", err.to_string()))?;
    Ok(Report::new(MissesOutcome { misses }))
}

// 10. impact
pub fn impact_cmd(ctx: &Ctx, args: &ImpactInput) -> Outcome<ImpactOutcome> {
    let db = open_graph_db(ctx)?;
    let max_depth = args.max_depth.unwrap_or(5);
    let result = query::get_impact(&db, args.symbol_id, max_depth)
        .map_err(|err| Failure::failed("graph.impact_failed", err.to_string()))?;
    Ok(Report::new(ImpactOutcome(result)))
}

// 11. mcp
pub fn mcp_cmd(
    ctx: &Ctx,
    tools: mcp::ToolSurface,
    groups: Option<&[crate::action::mcp::groups::ToolGroup]>,
) -> Outcome<McpOutcome> {
    let db = open_graph_db(ctx)?;
    let layout = discover_hall(ctx)?;
    let stdin = io::stdin();
    let stdout = io::stdout();
    let stdin_lock = stdin.lock();
    let stdout_lock = stdout.lock();
    let mut watch = watch::Watch::new(layout.clone());
    let _ = watch.probe(&db);
    mcp::run_mcp_server_watched(
        &db,
        Some(layout.root().as_std_path()),
        mcp::Surface { tools, groups },
        stdin_lock,
        stdout_lock,
        |repo| {
            let report = index_cmd(
                ctx,
                IndexInput {
                    repo: repo.map(str::to_owned),
                    full: false,
                    register_mcp: false,
                    paths: Vec::new(),
                },
            )
            .map_err(|err| err.to_string())?;
            serde_json::to_value(report.value).map_err(|err| err.to_string())
        },
        &mut watch,
    )
    .map_err(|err| Failure::failed("graph.mcp_failed", err.to_string()))?;
    Ok(Report::new(McpOutcome))
}

// 12. dead-code
pub fn dead_code_cmd(ctx: &Ctx, args: &DeadCodeInput) -> Outcome<DeadCodeOutcome> {
    let db = open_graph_db(ctx)?;
    let limit = args.limit.unwrap_or(50);
    let items = dead_code::execute_dead_code(&db, args.repo.as_deref(), limit)
        .map_err(|err| Failure::failed("graph.dead_code_failed", err.to_string()))?;
    Ok(Report::new(DeadCodeOutcome(items)))
}

// 13. complexity
pub fn complexity_cmd(ctx: &Ctx, args: &ComplexityInput) -> Outcome<ComplexityOutcome> {
    let db = open_graph_db(ctx)?;
    let limit = args.limit.unwrap_or(50);
    let items = complexity::execute_complexity(&db, args.repo.as_deref(), args.threshold, limit)
        .map_err(|err| Failure::failed("graph.complexity_failed", err.to_string()))?;
    Ok(Report::new(ComplexityOutcome(items)))
}

// 14. hierarchy
pub fn hierarchy_cmd(ctx: &Ctx, args: &HierarchyInput) -> Outcome<HierarchyOutcome> {
    let db = open_graph_db(ctx)?;
    let item = hierarchy::execute_hierarchy(&db, &args.symbol, args.repo.as_deref())
        .map_err(|err| Failure::failed("graph.hierarchy_failed", err.to_string()))?;
    Ok(Report::new(HierarchyOutcome(item)))
}

// 15. viz
pub fn viz_cmd(ctx: &Ctx, args: &VizInput) -> Outcome<VizOutcome> {
    let db = open_graph_db(ctx)?;
    let output_path = std::path::PathBuf::from(&args.output);
    let (data, resolved_path) = viz::execute_viz(&db, &output_path, args.repo.as_deref())
        .map_err(|err| Failure::failed("graph.viz_failed", err.to_string()))?;
    Ok(Report::new(VizOutcome {
        output_path: resolved_path,
        node_count: data.nodes.len(),
        edge_count: data.edges.len(),
    }))
}

// 16. view
pub fn view_cmd(ctx: &Ctx, input: GraphViewInput) -> Outcome<ViewSession> {
    let db = open_graph_db(ctx)?;

    let session = prepare_view_session(db, input).map_err(|err| {
        Failure::failed(
            "graph.view_failed",
            format!("Failed to start graph viewer: {err}"),
        )
    })?;

    Ok(Report::new(session))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/graph/explore_source.rs"]
mod explore_source_tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/graph/clean_stats.rs"]
mod clean_stats_tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/graph/misses_cmd.rs"]
mod misses_cmd_tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/graph/index_cmd_reconcile.rs"]
mod index_cmd_reconcile_tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/graph/index_cmd_paths.rs"]
mod index_cmd_paths_tests;
