//! Global skills: the ones of a person rather than of a hall, there in every
//! folder of a machine.
//!
//! `~/.ivar/global/repo/skills/` holds each one: whole when the person wrote
//! it, a pointer to a commit when it comes from GitHub. An agent finds them
//! through links in its own folder of the home directory. Which links should
//! exist is decided here, without any I/O.

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

use crate::domain::name::RepoName;
use crate::domain::provider::Provider;
use crate::domain::skill::{Source, is_commit};

/// The schema version of `config.json`.
pub(crate) const CONFIG_VERSION: u32 = 1;

/// What the person chose for this machine only: `config.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
// A person or an agent may edit the file: a misspelled key must not be
// ignored, then dropped by the next write.
#[serde(deny_unknown_fields)]
pub struct GlobalConfig {
    version: u32,
    /// The agents that get the skills.
    pub providers: BTreeSet<Provider>,
    /// The skills no agent gets.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub disabled: BTreeSet<String>,
}

impl GlobalConfig {
    #[must_use]
    pub fn new(providers: BTreeSet<Provider>, disabled: BTreeSet<String>) -> Self {
        Self {
            version: CONFIG_VERSION,
            providers,
            disabled,
        }
    }
}

impl Default for GlobalConfig {
    fn default() -> Self {
        Self::new(BTreeSet::from([Provider::ClaudeCode]), BTreeSet::new())
    }
}

/// One skill of the global repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalSkill {
    pub id: RepoName,
    pub description: Option<String>,
    pub source: Source,
}

impl GlobalSkill {
    /// The commit a pointer names. `None` for a skill the person wrote, and
    /// for a pointer that names none yet.
    #[must_use]
    pub fn commit(&self) -> Option<&str> {
        match &self.source {
            Source::Authored => None,
            Source::External(source) => source.sha.as_deref().filter(|sha| is_commit(sha)),
        }
    }
}

/// Whether `text` can name a GitHub repository, as `owner/name`. A pointer
/// comes from a file anyone with access to the repository can write, and its
/// `repo` becomes part of an address.
#[must_use]
pub fn is_github_repo(text: &str) -> bool {
    let named = |part: &str| {
        !matches!(part, "" | "." | "..")
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    };
    text.split_once('/')
        .is_some_and(|(owner, name)| named(owner) && named(name))
}

/// What an agent's folder should have at a skill's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wanted {
    /// A link to this directory.
    Link(Utf8PathBuf),
    /// What it has now: the version the pointer names is not on this machine.
    AsItIs,
}

/// What an agent's folder has at a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// A link, and where it points.
    Link(Utf8PathBuf),
    /// A file or a directory.
    Other,
}

/// One change in an agent's folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkStep {
    Link { name: String, target: Utf8PathBuf },
    Unlink { name: String },
}

/// What one agent's folder needs.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct LinkPlan {
    pub steps: Vec<LinkStep>,
    /// The names of skills something ivar did not install already has.
    pub taken: Vec<String>,
}

/// Compare what one agent's folder has with what it should have.
///
/// A link into `root` is one ivar made. Anything else is left alone, whatever
/// its name: at the name of a skill it is reported, elsewhere it is not even
/// mentioned.
#[must_use]
pub fn plan_links(
    root: &Utf8Path,
    wanted: &BTreeMap<String, Wanted>,
    found: &BTreeMap<String, Found>,
) -> LinkPlan {
    let ours = |found: &Found| matches!(found, Found::Link(target) if target.starts_with(root));
    let mut plan = LinkPlan::default();
    for (name, wanted) in wanted {
        match (found.get(name), wanted) {
            (Some(entry), _) if !ours(entry) => plan.taken.push(name.clone()),
            (Some(Found::Link(now)), Wanted::Link(target)) if now == target => {}
            (_, Wanted::Link(target)) => plan.steps.push(LinkStep::Link {
                name: name.clone(),
                target: target.clone(),
            }),
            (_, Wanted::AsItIs) => {}
        }
    }
    for (name, entry) in found {
        if ours(entry) && !wanted.contains_key(name) {
            plan.steps.push(LinkStep::Unlink { name: name.clone() });
        }
    }
    plan
}

/// The names a case-folding filesystem takes for one: in each folder of
/// `paths`, those of files and folders alike, as pairs of paths from the root.
/// What is below such a pair is not listed.
#[must_use]
pub fn same_names(paths: &[Utf8PathBuf]) -> Vec<(Utf8PathBuf, Utf8PathBuf)> {
    let mut folders: BTreeMap<&Utf8Path, BTreeSet<&str>> = BTreeMap::new();
    for path in paths {
        let mut below = path.as_path();
        while let (Some(folder), Some(name)) = (below.parent(), below.file_name()) {
            folders.entry(folder).or_default().insert(name);
            below = folder;
        }
    }
    let mut paired = BTreeSet::new();
    let mut pairs = Vec::new();
    // A folder sorts before what is in it, so its pair is known by then.
    for (folder, names) in folders {
        if folder.ancestors().any(|above| paired.contains(above)) {
            continue;
        }
        let mut alike: BTreeMap<String, Vec<Utf8PathBuf>> = BTreeMap::new();
        for name in names {
            alike
                .entry(name.to_lowercase())
                .or_default()
                .push(folder.join(name));
        }
        for group in alike.into_values().filter(|group| group.len() > 1) {
            for two in group.windows(2) {
                if let [first, second] = two {
                    pairs.push((first.clone(), second.clone()));
                }
            }
            paired.extend(group);
        }
    }
    pairs.sort();
    pairs
}

#[cfg(test)]
#[path = "../../tests/unit/domain/global.rs"]
mod tests;
