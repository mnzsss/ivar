//! A Linear issue as ivar copies it into a feature's planning files.
//!
//! The person reads and edits the text in Linear. ivar writes the same text to
//! `requirements.md`, `analysis.md` and the contract blocks of `plan.md` and
//! `tasks/*.md`, because approvals hold for files. What counts as a change is a
//! difference between the copy on disk and the copy rendered from Linear now,
//! so a status, a comment or a ticked criterion never counts.

use serde::{Deserialize, Deserializer};

use crate::domain::context::instructions::opened_fence;
use crate::domain::feature::Gate;
use crate::domain::plan_lint::PacketSource;

const COPIED_FROM: &str = "> Copied from Linear: ";
const EDIT_THERE: &str =
    "> Edit it there, then run `ivar plan refresh`. Changes made here are lost.";
const OPEN: &str = "<!-- linear:";
const CLOSE: &str = "<!-- /linear -->";
const UPLOADS: &str = "https://uploads.linear.app/";

/// An issue with everything a feature copies from it.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    #[serde(flatten)]
    pub task: Task,
    pub documents: Vec<Document>,
    pub sub_issues: SubIssues,
}

/// What an issue and each of its sub-issues have in common.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub identifier: String,
    pub title: String,
    pub url: String,
    #[serde(deserialize_with = "present")]
    pub description: Option<String>,
    pub status: String,
    pub status_type: String,
    pub trashed: bool,
    #[serde(deserialize_with = "present")]
    pub delegate: Option<Delegate>,
    pub relations: Vec<Relation>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Delegate {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Relation {
    pub relation_type: String,
    pub issue: Related,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Related {
    pub identifier: String,
    pub title: String,
    pub status_type: String,
}

/// A document attached to the issue. The analysis is one of them.
#[derive(Debug, Clone, Deserialize)]
pub struct Document {
    pub id: String,
    pub title: String,
    pub url: String,
    #[serde(deserialize_with = "present")]
    pub body: Option<String>,
    pub trashed: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SubIssues {
    pub page: Page,
    pub items: Vec<Task>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub has_more: bool,
}

/// A field that may be `null` but has to be there: Linear dropping it means the
/// tool changed, not that the text is empty.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<Option<T>, D::Error> {
    Option::deserialize(from)
}

impl Task {
    /// Somebody is working on it, on this machine or on another one.
    #[must_use]
    pub fn in_progress(&self) -> bool {
        self.status_type == "started"
    }

    /// Canceled, marked as a duplicate or deleted: nobody will do it.
    #[must_use]
    pub fn gone(&self) -> bool {
        self.trashed || matches!(self.status_type.as_str(), "canceled" | "duplicate")
    }

    fn closed(&self) -> bool {
        self.gone() || self.status_type == "completed"
    }

    fn blockers(&self) -> impl Iterator<Item = &Related> {
        self.relations
            .iter()
            .filter(|relation| relation.relation_type == "blockedBy")
            .map(|relation| &relation.issue)
    }
}

impl Issue {
    /// The issue itself or one of its sub-issues.
    fn member(&self, id: &str) -> Option<&Task> {
        std::iter::once(&self.task)
            .chain(&self.sub_issues.items)
            .find(|task| task.identifier == id)
    }

    /// The attached document `link` names: its link, or its id.
    #[must_use]
    pub fn document(&self, link: &str) -> Option<&Document> {
        let key = |text: &str| {
            let path = text.split(['?', '#']).next().unwrap_or_default();
            path.trim_end_matches('/')
                .rsplit(['/', '-'])
                .next()
                .unwrap_or_default()
                .to_owned()
        };
        self.documents
            .iter()
            .filter(|document| !document.trashed)
            .find(|document| document.id == link || key(&document.url) == key(link))
    }

    /// What the person should know and that stops nothing: work handed to
    /// another agent, a closed issue, a blocker outside this issue still open.
    /// Each entry is a warning code and its sentence.
    #[must_use]
    pub fn notices(&self) -> Vec<(&'static str, String)> {
        let mut found = Vec::new();
        if self.task.closed() {
            let state = if self.task.trashed {
                "Deleted"
            } else {
                &self.task.status
            };
            found.push((
                "linear.issue_closed",
                format!("{} is `{state}` in Linear", self.task.identifier),
            ));
        }
        for task in std::iter::once(&self.task).chain(&self.sub_issues.items) {
            if task.closed() {
                continue;
            }
            if let Some(delegate) = &task.delegate {
                found.push((
                    "linear.delegated",
                    format!(
                        "{} is delegated to {}: another agent may be working on it",
                        task.identifier, delegate.name
                    ),
                ));
            }
            for blocker in task.blockers().filter(|blocker| {
                self.member(&blocker.identifier).is_none()
                    && !matches!(
                        blocker.status_type.as_str(),
                        "completed" | "canceled" | "duplicate"
                    )
            }) {
                found.push((
                    "linear.blocked",
                    format!(
                        "{} is blocked by {}, still open: {}",
                        task.identifier, blocker.identifier, blocker.title
                    ),
                ));
            }
        }
        found
    }
}

/// The identifier in `raw`: `ABC-123` in any case, or the link of an issue.
#[must_use]
pub fn issue_id(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let id = match raw.split_once("linear.app/") {
        Some((_, path)) => path.split('/').skip_while(|part| *part != "issue").nth(1)?,
        None => raw,
    };
    let id = id.split(['?', '#']).next()?.to_ascii_uppercase();
    let (team, number) = id.split_once('-')?;
    let valid = team.starts_with(|c: char| c.is_ascii_uppercase())
        && team.chars().all(|c| c.is_ascii_alphanumeric())
        && !number.is_empty()
        && number.chars().all(|c| c.is_ascii_digit());
    valid.then_some(id)
}

/// `requirements.md` as copied from the issue.
#[must_use]
pub fn requirements(issue: &Issue) -> String {
    copy(
        &issue.task.title,
        &issue.task.url,
        issue.task.description.as_deref(),
    )
}

/// The Linear address a file was copied from; `None` for one written by hand.
#[must_use]
pub fn copied_from(text: &str) -> Option<&str> {
    text.lines().nth(2)?.strip_prefix(COPIED_FROM)
}

/// A copy with no text yet, which the next refresh fills in.
#[must_use]
pub fn stub(url: &str) -> String {
    copy("Requirements", url, None)
}

fn copy(title: &str, url: &str, body: Option<&str>) -> String {
    format!(
        "# {}\n\n{COPIED_FROM}{url}\n{EDIT_THERE}\n\n{}\n",
        title.trim(),
        clean(body)
    )
}

/// The text as it goes to disk, without what Linear changes when nobody edits
/// the issue: ticked criteria and signed links.
fn clean(text: Option<&str>) -> String {
    let lines: Vec<String> = text
        .unwrap_or_default()
        .lines()
        .map(|line| unticked(&unsigned(line)))
        .collect();
    lines.join("\n").trim().to_owned()
}

/// Linear signs the link of an uploaded file again on every read, for a few
/// minutes. The path alone says which file it is.
fn unsigned(line: &str) -> String {
    let token = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(at) = rest.find(UPLOADS) {
        let path = at + UPLOADS.len();
        let (_, tail) = rest.split_at(path);
        let end = tail.find(|c| !token(c) && !matches!(c, '/' | '%'));
        let (link, after) = rest.split_at(end.map_or(rest.len(), |end| path + end));
        out.push_str(link);
        rest = after.strip_prefix("?signature=").map_or(after, |signed| {
            let end = signed.find(|c| !token(c) && !matches!(c, '&' | '=' | '%'));
            let (signature, _) = signed.split_at(end.unwrap_or(signed.len()));
            // A full stop there ends the sentence, not the signature.
            signed.split_at(signature.trim_end_matches('.').len()).1
        });
    }
    out.push_str(rest);
    out
}

/// Ticking a criterion in Linear is progress, so every checkbox is copied open.
fn unticked(line: &str) -> String {
    let indent = line.len() - line.trim_start().len();
    let (indent, item) = line.split_at(indent);
    for bullet in ["- ", "* ", "+ "] {
        for ticked in ["[x] ", "[X] "] {
            if let Some(rest) = item
                .strip_prefix(bullet)
                .and_then(|rest| rest.strip_prefix(ticked))
            {
                return format!("{indent}{bullet}[ ] {rest}");
            }
        }
    }
    line.to_owned()
}

/// A contract block of `plan.md` or of a packet: the marker line, the issue it
/// names and the closing line, as indexes of `text.lines()`.
struct Block {
    open: usize,
    close: usize,
    issue: String,
}

/// The contract blocks of `text`, outside code fences. `Err` says which line
/// is wrong.
fn blocks(text: &str) -> Result<Vec<Block>, String> {
    let mut found = Vec::new();
    let mut open: Option<(usize, String)> = None;
    let mut fence: Option<(char, usize)> = None;
    for (at, line) in text.lines().enumerate() {
        let line = line.trim();
        if let Some((mark, len)) = fence {
            if line.len() >= len && line.chars().all(|c| c == mark) {
                fence = None;
            }
            continue;
        }
        fence = opened_fence(line);
        if fence.is_some() {
            continue;
        }
        if line == CLOSE {
            let Some((start, issue)) = open.take() else {
                return Err(format!("line {}: `{CLOSE}` closes nothing", at + 1));
            };
            found.push(Block {
                open: start,
                close: at,
                issue,
            });
        } else if let Some(id) = line
            .strip_prefix(OPEN)
            .and_then(|rest| rest.strip_suffix("-->"))
        {
            if let Some((start, _)) = open {
                return Err(unclosed(start));
            }
            let issue = issue_id(id).ok_or_else(|| {
                format!(
                    "line {}: `{}` is not an issue identifier",
                    at + 1,
                    id.trim()
                )
            })?;
            open = Some((at, issue));
        }
    }
    open.map_or(Ok(found), |(start, _)| Err(unclosed(start)))
}

fn unclosed(at: usize) -> String {
    format!("line {}: the marker has no `{CLOSE}` after it", at + 1)
}

/// `text` with every contract block filled from `issue`. A block that names an
/// issue outside it stays as it is: [`Source::compare`] reports it.
fn fill(text: &str, blocks: &[Block], issue: &Issue) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut next = 0;
    let lines: Vec<&str> = text.lines().collect();
    let keep = |out: &mut Vec<String>, from: usize, to: usize| {
        out.extend(
            lines
                .get(from..to)
                .unwrap_or_default()
                .iter()
                .map(|line| (*line).to_owned()),
        );
    };
    for block in blocks {
        let Some(task) = issue.member(&block.issue) else {
            continue;
        };
        keep(&mut out, next, block.open);
        out.push(format!("{OPEN}{} -->", block.issue));
        out.push(contract(task, issue));
        next = block.close;
    }
    keep(&mut out, next, lines.len());
    let mut filled = out.join("\n");
    if text.ends_with('\n') {
        filled.push('\n');
    }
    filled
}

/// The contract goes in as a quote, so no line of it can read as a field, a
/// step or a fence of the packet.
fn contract(task: &Task, issue: &Issue) -> String {
    let mut lines = vec![format!(
        "**Contract: {}** ({})",
        task.title.trim(),
        task.url
    )];
    let mut blockers: Vec<&str> = task
        .blockers()
        .map(|blocker| blocker.identifier.as_str())
        .filter(|id| issue.member(id).is_some())
        .collect();
    blockers.sort_unstable();
    if !blockers.is_empty() {
        lines.push(format!("Blocked by: {}", blockers.join(", ")));
    }
    lines.push(String::new());
    let body = clean(task.description.as_deref());
    lines.extend(body.lines().map(str::to_owned));
    lines
        .iter()
        .map(|line| format!("> {line}").trim_end().to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The planning files a feature has now. `None` for a file that is not there.
#[derive(Debug, Clone, Default)]
pub struct Files {
    pub requirements: Option<String>,
    pub analysis: Option<String>,
    pub plan: Option<String>,
    pub packets: Vec<PacketSource>,
}

/// What a feature copies: its issue, whether it took the short path, and the id
/// of its analysis document.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    pub issue: &'a Issue,
    pub short: bool,
    pub analysis: Option<&'a str>,
}

/// A file whose copy is not the text Linear has now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// Relative to the feature's directory, e.g. `tasks/01-export.md`.
    pub file: String,
    pub old: Option<String>,
    pub new: String,
}

/// How the files differ from Linear.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Comparison {
    pub changes: Vec<Change>,
    /// What no refresh can fix: a task without a packet, a canceled sub-issue.
    pub problems: Vec<String>,
}

impl Comparison {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.problems.is_empty()
    }
}

impl Source<'_> {
    /// Compare `files` with Linear, up to `gate`: approving the requirements
    /// says nothing about the analysis or the tasks.
    #[must_use]
    pub fn compare(&self, files: &Files, gate: Gate) -> Comparison {
        let mut found = Comparison::default();
        if !self.short || files.requirements.is_some() {
            found.expect(
                "requirements.md",
                files.requirements.as_deref(),
                requirements(self.issue),
            );
        }
        if gate == Gate::Requirements {
            return found;
        }
        self.compare_analysis(files, &mut found);
        if gate == Gate::Plan && files.plan.is_some() {
            self.compare_tasks(files, &mut found);
        }
        found
    }

    fn compare_analysis(&self, files: &Files, found: &mut Comparison) {
        match self.analysis {
            Some(id) => match self.issue.document(id) {
                Some(document) => found.expect(
                    "analysis.md",
                    files.analysis.as_deref(),
                    copy(&document.title, &document.url, document.body.as_deref()),
                ),
                None => found.problems.push(format!(
                    "the analysis document is no longer attached to {}",
                    self.issue.task.identifier
                )),
            },
            None if files.analysis.is_some() => found.problems.push(
                "analysis.md has no document in Linear: attach one to the issue and name its link with `ivar plan refresh --analysis <link>`"
                    .to_owned(),
            ),
            None => {}
        }
    }

    fn compare_tasks(&self, files: &Files, found: &mut Comparison) {
        let main = &self.issue.task.identifier;
        if self.issue.sub_issues.page.has_more {
            found.problems.push(format!(
                "{main} has more than 100 sub-issues: start from one of them"
            ));
        }
        let plan = files.plan.iter().map(|text| ("plan.md".to_owned(), text));
        let packets = files
            .packets
            .iter()
            .map(|packet| (format!("tasks/{}", packet.file), &packet.text));
        let mut cited: Vec<String> = Vec::new();
        for (file, text) in plan.chain(packets) {
            let blocks = match blocks(text) {
                Ok(blocks) => blocks,
                Err(why) => {
                    found.problems.push(format!("{file}, {why}"));
                    continue;
                }
            };
            // `plan.md` carries a contract only when there is no packet.
            if blocks.is_empty() && (file != "plan.md" || files.packets.is_empty()) {
                found.problems.push(format!(
                    "{file} has no contract: add `{OPEN}ID -->` and `{CLOSE}`"
                ));
            }
            for block in &blocks {
                match self.issue.member(&block.issue) {
                    None => found.problems.push(format!(
                        "{file} names {}, which is neither {main} nor one of its sub-issues",
                        block.issue
                    )),
                    Some(task) if task.gone() && task.identifier != *main => found.problems.push(
                        format!("{file} is for {}, canceled or deleted", block.issue),
                    ),
                    Some(_) => {}
                }
            }
            found.expect(&file, Some(text.as_str()), fill(text, &blocks, self.issue));
            cited.extend(blocks.into_iter().map(|block| block.issue));
        }
        for task in &self.issue.sub_issues.items {
            if !task.closed() && !cited.contains(&task.identifier) {
                found
                    .problems
                    .push(format!("{} has no packet: {}", task.identifier, task.title));
            }
        }
    }
}

impl Comparison {
    fn expect(&mut self, file: &str, old: Option<&str>, new: String) {
        if old != Some(new.as_str()) {
            self.changes.push(Change {
                file: file.to_owned(),
                old: old.map(str::to_owned),
                new,
            });
        }
    }
}

#[cfg(test)]
#[path = "../../tests/unit/domain/linear.rs"]
mod tests;
