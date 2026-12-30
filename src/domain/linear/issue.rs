//! The issue as Linear answers it: its fields, what they say about the work and
//! the identifier that names it.

use serde::{Deserialize, Deserializer, de::Error};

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
    #[serde(deserialize_with = "identifier")]
    pub identifier: String,
    #[serde(deserialize_with = "one_line")]
    pub title: String,
    #[serde(deserialize_with = "address")]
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
    #[serde(deserialize_with = "identifier")]
    pub identifier: String,
    #[serde(deserialize_with = "one_line")]
    pub title: String,
    pub status_type: String,
}

/// A document attached to the issue. The analysis is one of them.
#[derive(Debug, Clone, Deserialize)]
pub struct Document {
    pub id: String,
    #[serde(deserialize_with = "one_line")]
    pub title: String,
    #[serde(deserialize_with = "address")]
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

fn identifier<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    Some(String::deserialize(from)?)
        .filter(|id| is_identifier(id))
        .ok_or_else(|| D::Error::custom("an identifier is not like `ABC-123`"))
}

fn address<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    Some(String::deserialize(from)?)
        .filter(|url| is_address(url))
        .ok_or_else(|| D::Error::custom("an address has a space or a control character"))
}

/// A title goes in a heading, a quote and a sentence, and each is one line.
fn one_line<'de, D: Deserializer<'de>>(from: D) -> Result<String, D::Error> {
    let title = String::deserialize(from)?;
    Ok(title.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// Whether `id` is an identifier as Linear writes it, such as `ABC-123`.
#[must_use]
pub fn is_identifier(id: &str) -> bool {
    issue_id(id).as_deref() == Some(id)
}

/// Whether `url` stays on the line it is written to. `ivar session connect`
/// prints it in a comment of a text that people run through `eval`.
#[must_use]
pub fn is_address(url: &str) -> bool {
    !url.contains(|c: char| c.is_whitespace() || c.is_control())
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

    pub(super) fn closed(&self) -> bool {
        self.gone() || self.status_type == "completed"
    }

    pub(super) fn blockers(&self) -> impl Iterator<Item = &Related> {
        self.relations
            .iter()
            .filter(|relation| relation.relation_type == "blockedBy")
            .map(|relation| &relation.issue)
    }
}

impl Issue {
    /// The issue itself or one of its sub-issues.
    pub(super) fn member(&self, id: &str) -> Option<&Task> {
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
    /// another agent, an issue or a sub-issue nobody will do, a blocker outside
    /// this issue still open. A completed sub-issue is progress. Each entry is a
    /// warning code and its sentence.
    #[must_use]
    pub fn notices(&self) -> Vec<(&'static str, String)> {
        let mut found = Vec::new();
        for task in std::iter::once(&self.task).chain(&self.sub_issues.items) {
            if task.closed() {
                if task.gone() || task.identifier == self.task.identifier {
                    let state = if task.trashed {
                        "Deleted"
                    } else {
                        &task.status
                    };
                    found.push((
                        "linear.issue_closed",
                        format!("{} is `{state}` in Linear", task.identifier),
                    ));
                }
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
