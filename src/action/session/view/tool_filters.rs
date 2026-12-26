//! The MCP tool filters a session's view dir carries, in the file its harness
//! reads them from.

use camino::Utf8Path;

use super::MaterialiseReport;
use crate::domain::context::profile::{self, Resolved};
use crate::domain::context::tool_filter;
use crate::domain::provider::Provider;
use crate::error::{Failure, Warning};
use crate::harness::config;
use crate::infra::fs;
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;

/// Write the session's MCP tool filters where its harness reads them: the
/// server's own `tools` from `ivar.json`, narrowed by the profile.
///
/// Claude Code gets `permissions.deny` rules in the view's `.claude/settings.local.json`,
/// Codex gets `enabled_tools` / `disabled_tools` per server in the view's
/// `.codex/config.toml` (and only when it trusts the hall, since it loads
/// project config from nothing else). Only ivar's own entries are touched. A
/// server the harness cannot filter is reported `unsupported`, never filtered
/// by guesswork.
///
/// A filter grants nothing and is not the guard, which still decides what runs.
/// Claude Code neither shows nor runs a tool its rules deny.
/// A profile that does not resolve fails open and warns. Codex's entries are
/// cleared when the hall is untrusted; T3, OpenCode and Omp have no file ivar
/// writes, so there is nothing to clear.
pub(super) fn materialise_tool_filters(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    view_dir: &Utf8Path,
    profile: Option<&str>,
    report: &mut MaterialiseReport,
) {
    materialise_tool_filters_trusting(
        layout,
        manifest,
        provider,
        view_dir,
        profile,
        report,
        |layout| crate::providers::require_project_trusted(layout.root()),
    );
}

/// [`materialise_tool_filters`] with the Codex trust check passed in.
pub(super) fn materialise_tool_filters_trusting(
    layout: &Layout,
    manifest: &Manifest,
    provider: Provider,
    view_dir: &Utf8Path,
    profile: Option<&str>,
    report: &mut MaterialiseReport,
    codex_trust: impl FnOnce(&Layout) -> Result<(), Failure>,
) {
    let resolved =
        match crate::action::context::profile::resolved_for_view(layout, manifest, profile) {
            Ok(resolved) => resolved,
            Err(failure) => {
                report.warnings.push(Warning::new(
                    "context.tool_filter_unavailable",
                    view_dir.as_str(),
                    format!(
                        "the profile's tool filters were not applied: {}",
                        failure.what
                    ),
                ));
                Resolved::implicit(profile::Choice::Implicit)
            }
        };
    let hall = manifest.name();
    let filters = tool_filter::effective(manifest.mcp_servers(), &resolved, hall);
    let mut warn = |code: &'static str, server: &str, what: String| {
        report.warnings.push(Warning::new(code, server, what));
    };
    let outcome = match provider {
        Provider::ClaudeCode => {
            let (rules, unsupported) = tool_filter::claude_rules(&filters);
            for server in unsupported {
                warn(
                    "context.tool_filter_unsupported",
                    &server,
                    format!(
                        "Claude Code has no allow-only mechanism that excludes tools added later, so `{server}`'s `allow` list is not applied and its tools stay visible (the `allow` may come from combining the server's own `tools` with the profile's selection: a profile `allow` over a `deny` base becomes an allow list)"
                    ),
                );
            }
            let local_settings = view_dir.join(Provider::CLAUDE_LOCAL_SETTINGS);
            // The write must not fail open on a read-only `.claude` dir.
            let lifted = match local_settings.parent() {
                Some(dir) => {
                    fs::restore_write_bits(dir).map_err(|source| config::Error::Artifact {
                        path: dir.to_path_buf(),
                        source,
                    })
                }
                None => Ok(()),
            };
            lifted.and_then(|()| {
                let record = view_dir.join(Provider::CLAUDE_TOOL_FILTER_RECORD);
                config::materialise_claude_tool_filters(&local_settings, &record, hall, &rules)
            })
        }
        Provider::Codex => {
            // An untrusted hall gets no filter, and what an earlier
            // materialisation wrote is cleared, so it cannot go stale.
            let mut applied: &[tool_filter::ServerFilter] = &filters;
            if !filters.is_empty()
                && let Err(failure) = codex_trust(layout)
            {
                for filter in &filters {
                    warn(
                        "context.tool_filter_not_applied",
                        &filter.server,
                        format!(
                            "Codex loads project config only from a trusted project, so the tool filter for `{}` is not applied: {}",
                            filter.server, failure.what
                        ),
                    );
                }
                applied = &[];
            }
            write_codex_tool_filters(provider, view_dir, hall, applied, report)
        }
        Provider::T3 | Provider::OpenCode | Provider::Omp => {
            for filter in &filters {
                warn(
                    "context.tool_filter_unsupported",
                    &filter.server,
                    format!(
                        "{} has no verified native tool filter, so `{}` is not filtered",
                        provider.id(),
                        filter.server
                    ),
                );
            }
            return;
        }
    };
    if let Err(error) = outcome {
        report.warnings.push(Warning::new(
            "context.tool_filter_unwritten",
            view_dir.as_str(),
            format!("the tool filters were not fully written: {error}"),
        ));
    }
}

/// Write `applied` into the view's read-only Codex config dir: lift the
/// guard, write, put it back. A failure to put it back is a warning, since
/// that dir is what keeps the agent from lifting the filter.
fn write_codex_tool_filters(
    provider: Provider,
    view_dir: &Utf8Path,
    hall: &crate::domain::name::HallName,
    applied: &[tool_filter::ServerFilter],
    report: &mut MaterialiseReport,
) -> Result<config::Change, config::Error> {
    let config_dir = view_dir.join(provider.config_dir());
    // Still read-only on failure: nothing was written, so nothing to re-guard.
    fs::restore_write_bits(&config_dir).map_err(|source| config::Error::Artifact {
        path: config_dir.clone(),
        source,
    })?;
    let result =
        config::materialise_codex_tool_filters(&config_dir.join("config.toml"), hall, applied);
    if let Err(error) = fs::clear_write_bits(&config_dir) {
        report.warnings.push(Warning::new(
            "context.tool_filter_unguarded",
            config_dir.as_str(),
            format!(
                "the view's Codex config dir could not be made read-only again, so the agent could lift the tool filter: {error}"
            ),
        ));
    }
    result
}
