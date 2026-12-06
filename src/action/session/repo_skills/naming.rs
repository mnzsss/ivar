//! The name each repo skill gets in a session: bare when free, else
//! `<repo>--<name>`, never shadowing a hall or user skill.

use std::collections::{BTreeMap, BTreeSet};

use camino::Utf8PathBuf;

use crate::error::Warning;

use super::scan::RepoSkill;

pub(crate) const PREFIX_SEPARATOR: &str = "--";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Placement {
    Bare,
    Prefixed,
}

/// Where a planned skill comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Source {
    /// A skill a repo ships, reached through the view's repo link.
    Repo(RepoSkill),
    /// A hall skill scoped with `repos:`: its directory in the hall.
    Hall(Utf8PathBuf),
}

impl Source {
    /// What a warning about this skill names.
    pub(crate) fn label(&self) -> String {
        match self {
            Self::Repo(s) => format!("{}/{}", s.repo, s.source_rel),
            Self::Hall(dir) => dir.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Planned {
    pub source: Source,
    pub dest_name: String,
    pub placement: Placement,
}

#[derive(Debug, Default)]
pub(crate) struct Plan {
    pub entries: Vec<Planned>,
    pub warnings: Vec<Warning>,
}

impl Plan {
    /// Add a scoped hall skill under its own name (already reserved by the caller).
    pub(crate) fn add_hall(&mut self, name: String, dir: Utf8PathBuf) {
        self.entries.push(Planned {
            source: Source::Hall(dir),
            dest_name: name,
            placement: Placement::Bare,
        });
        self.entries.sort_by(|a, b| a.dest_name.cmp(&b.dest_name));
    }
}

pub(crate) fn plan(skills: Vec<RepoSkill>, reserved: &BTreeSet<String>) -> Plan {
    let mut per_name: BTreeMap<&str, usize> = BTreeMap::new();
    for s in &skills {
        *per_name.entry(s.name.as_str()).or_default() += 1;
    }
    let shared: BTreeSet<String> = per_name
        .into_iter()
        .filter(|(_, n)| *n > 1)
        .map(|(k, _)| k.to_owned())
        .collect();

    let mut out = Plan::default();
    let mut taken = reserved.clone();
    let mut ordered = skills;
    ordered.sort_by(|a, b| {
        (a.name.as_str(), a.repo.as_str()).cmp(&(b.name.as_str(), b.repo.as_str()))
    });
    for skill in ordered {
        let subject = format!("{}/{}", skill.repo, skill.source_rel);
        if !reserved.contains(&skill.name) && !shared.contains(&skill.name) {
            taken.insert(skill.name.clone());
            out.entries.push(Planned {
                dest_name: skill.name.clone(),
                placement: Placement::Bare,
                source: Source::Repo(skill),
            });
            continue;
        }
        let prefixed = format!("{}{PREFIX_SEPARATOR}{}", skill.repo, skill.name);
        if taken.contains(&prefixed) {
            out.warnings.push(Warning::new(
                "skill.repo_skipped",
                subject,
                format!(
                    "skipped: both `{}` and `{prefixed}` are already in use",
                    skill.name
                ),
            ));
            continue;
        }
        out.warnings.push(Warning::new(
            "skill.repo_prefixed",
            subject,
            format!(
                "`{}` is already in use; available as `{prefixed}`",
                skill.name
            ),
        ));
        taken.insert(prefixed.clone());
        out.entries.push(Planned {
            dest_name: prefixed,
            placement: Placement::Prefixed,
            source: Source::Repo(skill),
        });
    }
    out.entries.sort_by(|a, b| a.dest_name.cmp(&b.dest_name));
    out
}
