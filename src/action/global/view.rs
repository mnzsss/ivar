//! Read-only views of global skills.

use std::collections::BTreeSet;
use std::io;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::action::Ctx;
use crate::domain::global::GlobalSkill;
use crate::domain::provider::Provider;
use crate::domain::skill::{ExternalRef, Source, is_commit};
use crate::error::{Failure, Outcome, Report, Warning, WriteHuman};
use crate::infra::fs;
use crate::store::global::GlobalSkills;

use super::downloads::Scan;
use super::instructions::PATH;
use super::sync::{Moved, said};
use super::{Change, Global, Issue, command};

#[derive(Debug, Clone, Serialize)]
pub struct GlobalView {
    pub root: Utf8PathBuf,
    pub providers: BTreeSet<Provider>,
    pub skills: Vec<GlobalEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct GlobalEntry {
    pub id: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<ExternalRef>,
    pub enabled: bool,
    pub state: State,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum State {
    Ready,
    Changed,
    Kept,
    Missing,
    Unreadable,
    Unsafe,
}

#[derive(Debug, Clone, Serialize)]
#[serde(transparent)]
pub struct GlobalList(pub GlobalView);

#[derive(Debug, Clone, Serialize)]
pub struct GlobalStatus {
    #[serde(flatten)]
    pub view: GlobalView,
    /// What a sync would send; absent while no repository is linked, or when
    /// git could not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<Moved>,
    /// What a sync would send of the global instructions.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_instructions: Option<Change>,
}

impl GlobalStatus {
    pub fn is_empty(&self) -> bool {
        self.view.skills.is_empty()
            && self.pending.as_ref().is_none_or(Moved::is_empty)
            && self.pending_instructions.is_none()
    }
}

impl Global {
    /// The skills, and why any of them is unreadable for its download.
    pub(super) fn view(&self) -> Result<(GlobalView, Vec<Warning>), Failure> {
        let found = self.skills()?;
        let scan = self.scan(&found)?;
        Ok(self.view_of(&found, &scan))
    }

    /// [`Global::view`] for a command that already read the skills and their
    /// downloads.
    pub(super) fn view_of(&self, found: &GlobalSkills, scan: &Scan) -> (GlobalView, Vec<Warning>) {
        let changed = scan.changed(found);
        let mut entries = Vec::new();
        for skill in &found.skills {
            entries.push(self.entry(skill, &changed, scan));
        }
        for (id, _) in &found.unreadable {
            entries.push(GlobalEntry {
                id: id.clone(),
                description: String::new(),
                source: None,
                enabled: !self.config.disabled.contains(id),
                state: State::Unreadable,
            });
        }
        let unread = self.unread_in_use(found, scan);
        for id in unread.keys() {
            if let Some(entry) = entries.iter_mut().find(|item| &item.id == id) {
                entry.state = State::Unreadable;
            } else {
                entries.push(GlobalEntry {
                    id: id.clone(),
                    description: String::new(),
                    source: None,
                    enabled: !self.config.disabled.contains(id),
                    state: State::Unreadable,
                });
            }
        }
        for (id, dir) in &changed {
            if entries.iter().any(|item| &item.id == id) {
                continue;
            }
            let safe = fs::links_stay_inside(dir).is_ok();
            entries.push(GlobalEntry {
                id: id.clone(),
                description: if safe {
                    read_description(dir)
                } else {
                    String::new()
                },
                source: None,
                enabled: !self.config.disabled.contains(id),
                state: if safe { State::Kept } else { State::Unsafe },
            });
        }
        entries.sort_by(|a, b| a.id.cmp(&b.id));
        let view = GlobalView {
            root: self.layout.root().to_path_buf(),
            providers: self.config.providers.clone(),
            skills: entries,
        };
        let warnings = unread
            .iter()
            .map(|(id, failure)| {
                Issue::download_unreadable(id, &self.layout.downloads(id), failure).into()
            })
            .collect();
        (view, warnings)
    }

    fn entry(
        &self,
        skill: &GlobalSkill,
        changed: &std::collections::BTreeMap<String, Utf8PathBuf>,
        scan: &Scan,
    ) -> GlobalEntry {
        let id = skill.id.as_str();
        let source = match &skill.source {
            Source::External(source) => Some(source.clone()),
            _ => None,
        };
        let content = self.content(skill, scan, changed);
        let state = match content {
            None => State::Missing,
            Some(ref dir)
                if fs::read_symlink(dir)
                    .is_ok_and(|target| target == fs::SymlinkTarget::Absent) =>
            {
                State::Missing
            }
            Some(ref dir) if !fs::is_real_dir(dir).unwrap_or(false) => State::Unsafe,
            Some(ref dir) if fs::links_stay_inside(dir).is_err() => State::Unsafe,
            Some(ref dir) if changed.get(id).is_some_and(|changed| changed == dir) => {
                State::Changed
            }
            Some(_) => State::Ready,
        };
        let description = content
            .as_deref()
            .filter(|dir| fs::links_stay_inside(dir).is_ok())
            .map(read_description)
            .filter(|text| !text.is_empty())
            .or_else(|| skill.description.clone())
            .unwrap_or_default();
        GlobalEntry {
            id: id.to_owned(),
            description,
            source,
            enabled: !self.config.disabled.contains(id),
            state,
        }
    }
}

fn read_description(dir: &Utf8Path) -> String {
    let file = dir.join("SKILL.md");
    let Ok(Some(text)) = fs::read_text(&file) else {
        return String::new();
    };
    crate::infra::frontmatter::parse_at::<Meta>(&file, &text)
        .map(|meta| meta.description)
        .unwrap_or_default()
}
#[derive(serde::Deserialize)]
struct Meta {
    description: String,
}

pub fn list(ctx: &Ctx) -> Outcome<GlobalList> {
    let global = Global::read(ctx)?;
    let (view, warnings) = global.view()?;
    Ok(Report::with_warnings(GlobalList(view), warnings))
}
pub fn status(ctx: &Ctx) -> Outcome<GlobalStatus> {
    let global = Global::read(ctx)?;
    let (view, mut warnings) = global.view()?;
    let (status, warning) = global.with_pending(view);
    warnings.extend(warning);
    Ok(Report::with_warnings(status, warnings))
}

impl Global {
    /// The skills and what is not sent yet. A git failure costs only the
    /// second, so it comes back as a warning beside the status.
    fn with_pending(&self, view: GlobalView) -> (GlobalStatus, Option<Warning>) {
        let (mut pending, warning) = match self.pending() {
            Ok(pending) => (pending, None),
            Err(failure) => (
                None,
                Some(
                    Warning::new(
                        "skill.global.pending_unknown",
                        "global",
                        format!("what is not sent yet could not be read: {}", failure.what),
                    )
                    .advisory(),
                ),
            ),
        };
        let pending_instructions = pending.as_mut().and_then(|pending| pending.remove(PATH));
        let status = GlobalStatus {
            view,
            pending,
            pending_instructions,
        };
        (status, warning)
    }
}

pub fn view_beside_hall<'a>(
    ctx: &Ctx,
    hall: impl IntoIterator<Item = &'a str>,
    warnings: &mut Vec<Warning>,
) -> Option<GlobalView> {
    beside_hall(ctx, hall, warnings).map(|(_, view)| view)
}

fn beside_hall<'a>(
    ctx: &Ctx,
    hall: impl IntoIterator<Item = &'a str>,
    warnings: &mut Vec<Warning>,
) -> Option<(Global, GlobalView)> {
    let global = match Global::read(ctx) {
        Ok(global) => global,
        Err(failure) if failure.code == "skill.global.no_home" => return None,
        Err(failure) => {
            warnings.push(unreadable(&failure));
            return None;
        }
    };
    let (view, unread) = match global.view() {
        Ok(viewed) => viewed,
        Err(failure) => {
            warnings.push(unreadable(&failure));
            return None;
        }
    };
    warnings.extend(unread.into_iter().map(Warning::advisory));
    let names: BTreeSet<&str> = hall.into_iter().collect();
    let duplicates: Vec<_> = view
        .skills
        .iter()
        .filter(|s| s.enabled && s.state != State::Unsafe && names.contains(s.id.as_str()))
        .map(|s| s.id.clone())
        .collect();
    for id in duplicates {
        warnings.push(Warning::new("skill.duplicate_name", &id, format!("`{id}` is a skill of this hall and a global one, and each agent has its own rule for which of the two it uses. `{}` leaves only the hall's", command("disable", &id))).advisory());
    }
    Some((global, view))
}

fn unreadable(failure: &Failure) -> Warning {
    Warning::new(
        "skill.global.unreadable",
        "global",
        format!("the global skills could not be read: {}", failure.what),
    )
    .advisory()
}

pub fn status_beside_hall<'a>(
    ctx: &Ctx,
    hall: impl IntoIterator<Item = &'a str>,
    warnings: &mut Vec<Warning>,
) -> Option<GlobalStatus> {
    let (global, view) = beside_hall(ctx, hall, warnings)?;
    let (status, warning) = global.with_pending(view);
    warnings.extend(warning);
    Some(status)
}

impl WriteHuman for GlobalList {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        write_list(&self.0, w)
    }
}
impl WriteHuman for GlobalStatus {
    fn write_human(&self, w: &mut impl io::Write) -> io::Result<()> {
        write_status(self, w)
    }
}
fn write_list(view: &GlobalView, w: &mut impl io::Write) -> io::Result<()> {
    if view.skills.is_empty() {
        return writeln!(
            w,
            "No global skills. `ivar skill create -g` starts one, and `ivar skill add -g` brings one from GitHub."
        );
    }
    writeln!(w, "Global skills in {}:", view.root)?;
    let mut table = crate::infra::table::new(&["SKILL", "DESCRIPTION", "ORIGIN"]);
    for s in &view.skills {
        table.add_row(vec![
            s.id.as_str(),
            s.description.as_str(),
            if s.enabled {
                "global"
            } else {
                "global (disabled)"
            },
        ]);
    }
    crate::infra::table::write(w, &table)
}
fn write_status(status: &GlobalStatus, w: &mut impl io::Write) -> io::Result<()> {
    write_skills(&status.view, w)?;
    let none = Moved::new();
    let waiting = said(
        status.pending.as_ref().unwrap_or(&none),
        status.pending_instructions,
    );
    if waiting.is_empty() {
        return Ok(());
    }
    writeln!(w, "Not sent yet: {waiting}. `ivar skill sync -g` sends it.")
}
fn write_skills(view: &GlobalView, w: &mut impl io::Write) -> io::Result<()> {
    if view.skills.is_empty() {
        return writeln!(
            w,
            "No global skills. `ivar skill create -g` starts one, and `ivar skill add -g` brings one from GitHub."
        );
    }
    writeln!(w, "Global skills in {}:", view.root)?;
    for s in &view.skills {
        let kind = if s.source.is_some() {
            "E"
        } else if matches!(s.state, State::Kept | State::Unreadable) {
            "?"
        } else {
            "A"
        };
        let mut notes = Vec::new();
        if let Some(source) = &s.source {
            notes.push(match &source.sha {
                Some(sha) if is_commit(sha) => format!("{} at {}", source.repo, &sha[..7]),
                _ => source.repo.clone(),
            });
            if !source.categories.is_empty() {
                notes.push(format!("categories: {}", source.categories.join(", ")));
            }
        }
        match s.state {
            State::Changed => notes.push("changed on this machine".into()),
            State::Kept => notes.push("no longer in the repository, kept with your changes".into()),
            State::Missing => notes.push("not downloaded".into()),
            State::Unsafe => notes.push("not safe to install".into()),
            State::Unreadable => notes.push("cannot be read".into()),
            State::Ready => {}
        }
        if !s.enabled {
            notes.push("disabled".into());
        }
        writeln!(
            w,
            "  [{kind}] {}{}",
            s.id,
            if notes.is_empty() {
                String::new()
            } else {
                format!(" ({})", notes.join(", "))
            }
        )?;
    }
    writeln!(
        w,
        "Agents: {}.",
        view.providers
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/view.rs"]
mod tests;
