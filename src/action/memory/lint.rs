//! `ivar memory lint`: the page rules checked against the files on disk.

use serde::Serialize;

use crate::action::memory::reindex::walk_pages;
use crate::action::{Ctx, discover_hall};
use crate::domain::finding::{Finding, Severity};
use crate::domain::memory_page::{PERSONAL_ROOT, Page, PageIssueCode};
use crate::error::{Outcome, Report, WriteHuman};
use crate::store::layout::Layout;
use crate::store::manifest::Manifest;
use crate::store::memory::anchors;
use crate::store::memory::page_source::{parse_page, validate_page};

/// A lint issue is the shared [`Finding`]: its `subject` is the page path and
/// its `fix` is empty unless the message alone is not enough.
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
    let repos: Option<Vec<String>> = Manifest::read(layout).ok().flatten().map(|manifest| {
        manifest
            .repos()
            .iter()
            .map(|repo| repo.name().as_str().to_owned())
            .collect()
    });
    for file in walk_pages(layout) {
        let Ok(source) = std::fs::read_to_string(&file.path) else {
            continue;
        };
        for issue in validate_page(&file.rel, &source) {
            found.push(error(&file.rel, lint_code(issue.code), issue.message));
        }
        if let Ok(page) = parse_page(&file.rel, &source) {
            found.extend(broken_links(layout, &file.rel, &page.body));
            found.extend(preference_issues(repos.as_deref(), &page));
        }
    }
    found.extend(duplicate_update_numbers(layout));
    found.extend(broken_anchor_warnings(layout, true));
    found
}

/// The page stays usable with the repo as written and personal required ignored.
/// Skip repo validation if the manifest could not be read.
fn preference_issues(repos: Option<&[String]>, page: &Page) -> Vec<LintIssue> {
    let warning = |code, message: String, fix: &str| {
        Finding::with_severity(Severity::Warning, code, page.path.as_str(), message, fix)
    };
    let mut found: Vec<LintIssue> = repos
        .map(|known| {
            page.meta
                .repos
                .iter()
                .filter(|name| !known.contains(name))
                .map(|name| {
                    warning(
                        "lint.repo_unknown",
                        format!("`repos` names `{name}`, which `ivar.json` does not declare"),
                        "Use a name from `ivar.json`, or remove it.",
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    if page.meta.required && page.path.starts_with(PERSONAL_ROOT) {
        found.push(warning(
            "lint.required_personal",
            "`required` has no effect on a personal page".to_owned(),
            "Remove it, or write the page as shared.",
        ));
    }
    found
}

/// The file names in `docs/memory/update/`. A missing directory is empty; any
/// other read error is returned.
pub(crate) fn update_file_names(layout: &Layout) -> std::io::Result<Vec<String>> {
    scan_update_dir(layout, |_| true)
}

/// The names of the entries of `docs/memory/update/` that `keep` accepts.
fn scan_update_dir(
    layout: &Layout,
    keep: impl Fn(&std::fs::DirEntry) -> bool,
) -> std::io::Result<Vec<String>> {
    let entries = match std::fs::read_dir(layout.update_pages_dir()) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(err),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        if keep(&entry) {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    Ok(names)
}

const DUPLICATE_FIX: &str = "Numbers already committed stay as they are. Rename a new file to the next free number, or accept the number in `memory.accepted_update_numbers`.";

/// A warning for each `NNN-` number that more than one slug of
/// `docs/memory/update/` carries, pages and cleanup records alike. A page and
/// its `.cleanup.json` share a slug and count once. A warning, not an error:
/// applied records are never renumbered. Numbers listed in
/// `memory.accepted_update_numbers` are not reported.
fn duplicate_update_numbers(layout: &Layout) -> Vec<LintIssue> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut findings = Vec::new();
    let accepted: Vec<u32> = match crate::store::manifest::Manifest::read(layout) {
        Ok(manifest) => manifest
            .map(|manifest| manifest.memory_accepted_update_numbers().to_vec())
            .unwrap_or_default(),
        Err(err) => {
            findings.push(Finding::with_severity(
                Severity::Warning,
                "lint.manifest_unreadable",
                "ivar.json",
                format!("{err}; `memory.accepted_update_numbers` is ignored"),
                "",
            ));
            Vec::new()
        }
    };
    let mut by_number: BTreeMap<u32, (BTreeSet<String>, Vec<String>)> = BTreeMap::new();
    // Directories (image folders) are left out; an unreadable directory has none.
    let names = scan_update_dir(layout, |entry| {
        entry.file_type().is_ok_and(|kind| kind.is_file())
    })
    .unwrap_or_default();
    for name in names {
        if let Some((number, rest)) = crate::domain::memory_page::number_prefix(&name) {
            let slug = rest
                .strip_suffix(".cleanup.json")
                .or_else(|| rest.strip_suffix(".md"))
                .unwrap_or(rest)
                .to_owned();
            let entry = by_number.entry(number).or_default();
            entry.0.insert(slug);
            entry.1.push(name);
        }
    }
    findings.extend(by_number
        .into_iter()
        .filter(|(number, (slugs, _))| slugs.len() > 1 && !accepted.contains(number))
        .map(|(number, (_, mut names))| {
            names.sort();
            Finding::with_severity(
                Severity::Warning,
                "lint.update_number_duplicate",
                "docs/memory/update",
                format!(
                    "{} share the number {number:03}; the next update page or cleanup record takes the highest number plus one",
                    names.join(", ")
                ),
                DUPLICATE_FIX,
            )
        }));
    findings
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
