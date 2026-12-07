//! Read-only checks on the memory pages under `docs/memory/` and `.ivar/memory/`.

use crate::action::memory::legacy::migration_command;
use crate::action::memory::reindex::{read_state, walk_pages};
use crate::domain::memory_page::PageIssueCode;
use crate::git::exec::changed_paths;
use crate::store::layout::Layout;
use crate::store::memory::page_source::validate_page;

use crate::domain::finding::Finding;

/// Regions `ivar feature cleanup` used to maintain in `HALL.md` before memory pages.
const LEGACY_HALL_REGIONS: [&str; 2] = ["ivar:product-docs", "ivar:updates"];
const UNCOMMITTED_EXAMPLES: usize = 5;

pub(super) fn page_diagnoses(layout: &Layout, hall_is_git: bool) -> Vec<Finding> {
    let mut findings = Vec::new();
    findings.extend(legacy_docs(layout, hall_is_git));
    findings.extend(legacy_hall_index(layout));
    findings.extend(uncommitted(layout));
    findings.extend(index_failed(layout));
    findings.extend(page_issues(layout));
    findings
}

const fn doctor_code(issue: PageIssueCode) -> &'static str {
    match issue {
        PageIssueCode::KindUnknown => "memory.page_kind_unknown",
        PageIssueCode::KindMismatch
        | PageIssueCode::FrontmatterInvalid
        | PageIssueCode::ExpiresAtInvalid => "memory.page_invalid",
        PageIssueCode::Misplaced => "memory.page_misplaced",
        PageIssueCode::FieldUnknown => "memory.page_field_unknown",
    }
}

const fn issue_fix(issue: PageIssueCode) -> &'static str {
    match issue {
        PageIssueCode::KindUnknown => "Move the page into a known kind directory.",
        PageIssueCode::KindMismatch => "Make the `kind` field match the directory or remove it.",
        PageIssueCode::FrontmatterInvalid => "Fix the frontmatter so it parses.",
        PageIssueCode::ExpiresAtInvalid => "Set `expires_at` to an RFC 3339 timestamp.",
        PageIssueCode::Misplaced => {
            "Rename the file to a kebab-case slug directly under its kind directory."
        }
        PageIssueCode::FieldUnknown => "Remove the field or rename it to a supported one.",
    }
}

fn page_issues(layout: &Layout) -> Vec<Finding> {
    walk_pages(layout)
        .into_iter()
        .filter_map(|file| {
            let source = std::fs::read_to_string(&file.path).ok()?;
            Some((file.rel.clone(), validate_page(&file.rel, &source)))
        })
        .flat_map(|(rel, issues)| {
            issues.into_iter().map(move |issue| {
                Finding::new(
                    doctor_code(issue.code),
                    rel.clone(),
                    format!("`{rel}`: {}", issue.message),
                    issue_fix(issue.code).to_owned(),
                )
            })
        })
        .collect()
}

fn legacy_docs(layout: &Layout, hall_is_git: bool) -> Option<Finding> {
    migration_command(layout, hall_is_git).map(|fix| {
        Finding::new(
            "memory.legacy_docs",
            "docs/product",
            "pages still live in docs/product or docs/updates",
            fix,
        )
    })
}

/// `HALL.md` still carrying a region ivar no longer writes or reads. It reaches
/// every session through the generated root instructions file.
fn legacy_hall_index(layout: &Layout) -> Option<Finding> {
    let text = std::fs::read_to_string(layout.hall_instructions()).ok()?;
    let found: Vec<&str> = LEGACY_HALL_REGIONS
        .into_iter()
        .filter(|region| text.contains(&format!("<!-- {region}:start -->")))
        .collect();
    (!found.is_empty()).then(|| {
        Finding::new(
            "memory.legacy_hall_index",
            "HALL.md",
            format!(
                "HALL.md still has the dead {} region(s), which ivar no longer reads or writes",
                found
                    .iter()
                    .map(|region| format!("`{region}`"))
                    .collect::<Vec<_>>()
                    .join(" and ")
            ),
            "Delete the `ivar:product-docs` and `ivar:updates` regions from HALL.md, markers \
              included; find the pages with `memory_query`."
                .to_owned(),
        )
    })
}

fn uncommitted(layout: &Layout) -> Option<Finding> {
    let changed: Vec<_> = changed_paths(layout.root())
        .ok()?
        .into_iter()
        .filter(|path| path.starts_with("docs/memory"))
        .collect();
    (!changed.is_empty()).then(|| {
        Finding::new(
            "memory.page_uncommitted",
            "docs/memory",
            format!(
                "{} page file(s) not committed, e.g. {}",
                changed.len(),
                changed
                    .iter()
                    .take(UNCOMMITTED_EXAMPLES)
                    .map(|path| path.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            "Commit them with the commit skill.".to_owned(),
        )
    })
}

fn index_failed(layout: &Layout) -> Option<Finding> {
    read_state(layout).last_error.map(|error| {
        Finding::new(
            "memory.index_failed",
            "docs/memory",
            format!("the last page reindex failed: {error}"),
            "Run `ivar memory reindex`.".to_owned(),
        )
    })
}
