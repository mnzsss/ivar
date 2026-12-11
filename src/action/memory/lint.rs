//! `ivar memory lint`: the page rules checked against the files on disk.

use serde::Serialize;

use crate::action::memory::reindex::walk_pages;
use crate::action::{Ctx, discover_hall};
use crate::domain::finding::{Finding, Severity};
use crate::domain::memory_page::PageIssueCode;
use crate::error::{Outcome, Report, WriteHuman};
use crate::store::layout::Layout;
use crate::store::memory::anchors;
use crate::store::memory::page_source::{parse_page, validate_page};

/// A lint issue is the shared [`Finding`]: its `subject` is the page path and
/// its `fix` is empty, because lint messages already say what to change.
pub type LintIssue = Finding;

#[derive(Debug, Serialize)]
pub struct LintOutcome {
    pub issues: Vec<LintIssue>,
}

impl LintOutcome {
    #[must_use]
    pub fn has_errors(&self) -> bool {
        self.issues
            .iter()
            .any(|issue| issue.severity == Severity::Error)
    }
}

impl WriteHuman for LintOutcome {
    fn write_human(&self, w: &mut impl std::io::Write) -> std::io::Result<()> {
        for issue in &self.issues {
            writeln!(w, "{}: {} {}", issue.subject, issue.code, issue.message)?;
        }
        Ok(())
    }
}

const fn lint_code(issue: PageIssueCode) -> &'static str {
    match issue {
        PageIssueCode::KindUnknown => "lint.kind_unknown",
        PageIssueCode::KindMismatch
        | PageIssueCode::FrontmatterInvalid
        | PageIssueCode::ExpiresAtInvalid => "lint.frontmatter_invalid",
        PageIssueCode::Misplaced => "lint.misplaced",
        PageIssueCode::FieldUnknown => "lint.field_unknown",
    }
}

fn error(rel: &str, code: &'static str, message: impl Into<String>) -> LintIssue {
    Finding::with_severity(Severity::Error, code, rel, message, "")
}

#[must_use]
pub fn lint_in(layout: &Layout) -> Vec<LintIssue> {
    let mut found = Vec::new();
    for file in walk_pages(layout) {
        let Ok(source) = std::fs::read_to_string(&file.path) else {
            continue;
        };
        for issue in validate_page(&file.rel, &source) {
            found.push(error(&file.rel, lint_code(issue.code), issue.message));
        }
        if let Ok(page) = parse_page(&file.rel, &source) {
            found.extend(broken_links(layout, &file.rel, &page.body));
        }
    }
    found.extend(duplicate_update_numbers(layout));
    found.extend(broken_anchor_warnings(layout, true));
    found
}

/// The file names in `docs/memory/update/`. A missing directory is empty; any
/// other read error is returned.
pub(crate) fn update_file_names(layout: &Layout) -> std::io::Result<Vec<String>> {
    let entries = match std::fs::read_dir(layout.update_pages_dir()) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    entries
        .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
        .collect()
}

/// A warning for each `NNN-` number that more than one file of
/// `docs/memory/update/` carries, pages and cleanup records alike. A warning,
/// not an error: applied records are never renumbered.
fn duplicate_update_numbers(layout: &Layout) -> Vec<LintIssue> {
    let mut by_number: std::collections::BTreeMap<u32, Vec<String>> =
        std::collections::BTreeMap::new();
    // An unreadable directory is the lint's own business elsewhere; here it
    // simply has no numbers to compare.
    for name in update_file_names(layout).unwrap_or_default() {
        if let Some((number, _)) = crate::domain::memory_page::number_prefix(&name) {
            by_number.entry(number).or_default().push(name);
        }
    }
    by_number
        .into_iter()
        .filter(|(_, names)| names.len() > 1)
        .map(|(number, mut names)| {
            names.sort();
            Finding::with_severity(
                Severity::Warning,
                "lint.update_number_duplicate",
                "docs/memory/update",
                format!(
                    "{} share the number {number:03}; the next update page or cleanup record takes the highest number plus one",
                    names.join(", ")
                ),
                "",
            )
        })
        .collect()
}

/// The broken links and citations of the memory pages, read-only: unlike
/// [`lint_in`] it never refreshes the graph first, so the anchors are as the
/// last index left them.
#[must_use]
pub fn reference_issues(layout: &Layout) -> Vec<LintIssue> {
    let mut found = Vec::new();
    for file in walk_pages(layout) {
        let Ok(source) = std::fs::read_to_string(&file.path) else {
            continue;
        };
        if let Ok(page) = parse_page(&file.rel, &source) {
            found.extend(broken_links(layout, &file.rel, &page.body));
        }
    }
    found.extend(broken_anchor_warnings(layout, false));
    found
}

/// # Errors
///
/// Fails when no hall is found from the working directory.
pub fn lint(ctx: &Ctx) -> Outcome<LintOutcome> {
    let layout = discover_hall(ctx)?;
    Ok(Report::new(LintOutcome {
        issues: lint_in(&layout),
    }))
}

const ANCHOR_BROKEN_HINT: &str = "which the graph does not have; fix or remove the citation, or run `ivar memory reindex` if the graph was just updated";

fn broken_anchor_warnings(layout: &Layout, refresh: bool) -> Vec<LintIssue> {
    if !layout.graph_db().exists() || !layout.memory_db().exists() {
        return Vec::new();
    }
    let refresh_failure = refresh
        .then(|| crate::action::memory::reindex::refresh_if_free_keeping_anchors(layout).err())
        .flatten()
        .map(|failure| {
            Finding::with_severity(
                Severity::Warning,
                "lint.reindex_failed",
                "docs/memory",
                failure.what,
                "",
            )
        });
    let Ok(conn) = crate::store::memory::db::open_read_only(layout.memory_db().as_std_path())
    else {
        return refresh_failure.into_iter().collect();
    };
    if !anchors::attach_graph(&conn, &layout.graph_db()).is_attached() {
        return refresh_failure.into_iter().collect();
    }
    let broken = anchors::broken_anchors(&conn).unwrap_or_default();
    anchors::detach_graph(&conn);
    refresh_failure
        .into_iter()
        .chain(broken.into_iter().map(|(page, anchor)| {
            let message = match anchor.symbol {
                Some(symbol) => format!(
                    "cites `{symbol}` in {}:{}, {ANCHOR_BROKEN_HINT}",
                    anchor.repo, anchor.path
                ),
                None => format!(
                    "cites {}:{}, {ANCHOR_BROKEN_HINT}",
                    anchor.repo, anchor.path
                ),
            };
            Finding::with_severity(Severity::Warning, "lint.anchor_broken", page, message, "")
        }))
        .collect()
}

fn broken_links(layout: &Layout, rel: &str, body: &str) -> Vec<LintIssue> {
    markdown_targets(body)
        .into_iter()
        .filter_map(|target| resolve_relative(rel, &target))
        .filter(|resolved| resolved.starts_with("docs/memory/") && resolved.ends_with(".md"))
        .filter(|resolved| !layout.root().join(resolved).exists())
        .map(|resolved| {
            error(
                rel,
                "lint.link_broken",
                format!("links to {resolved}, which does not exist"),
            )
        })
        .collect()
}

fn markdown_targets(body: &str) -> Vec<String> {
    let mut targets = Vec::new();
    let mut fenced = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let mut rest = line;
        while let Some((_, after)) = rest.split_once("](") {
            let Some((destination, tail)) = after.split_once(')') else {
                break;
            };
            let target = destination.split('#').next().unwrap_or("").trim();
            if !target.is_empty() && !target.contains("://") {
                targets.push(target.to_owned());
            }
            rest = tail;
        }
    }
    targets
}

fn resolve_relative(page_rel: &str, target: &str) -> Option<String> {
    let mut parts: Vec<&str> = page_rel.split('/').collect();
    parts.pop();
    for segment in target.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

#[cfg(test)]
#[path = "../../../tests/unit/action/memory/lint.rs"]
mod tests;
