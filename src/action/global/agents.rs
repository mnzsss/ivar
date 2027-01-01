//! The folders of the agents, and the links in them.

use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::global::{Found, LinkPlan, LinkStep, Wanted, plan_links};
use crate::domain::provider::Provider;
use crate::error::Failure;
use crate::infra::fs;
use crate::store::global::GlobalSkills;
use crate::store::harness_profile::state;

use super::downloads::Scan;
use super::{Global, Issue};

/// A folder an agent reads skills from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentFolder {
    pub dir: Utf8PathBuf,
    /// Whether an agent that leads here was chosen.
    pub chosen: bool,
}

/// Prepare the global skills and chosen agent folders before a session's
/// Landlock rules are created.
pub fn folders_to_write(ctx: &crate::action::Ctx) -> Result<Vec<Utf8PathBuf>, Failure> {
    let layout = crate::store::layout::GlobalLayout::at(&super::real_home(ctx)?);
    if layout.root().is_dir()
        && (state::journal_pending(&layout) || state::skills_paused(&layout).is_some())
    {
        return Ok(vec![layout.repo()]);
    }
    let global = if state::restricted(&layout) {
        // Landlock can grant existing siblings of the protected profile.
        // Prepare the stable directories and lock before applying its rules.
        let global = Global::write(ctx)?;
        for dir in [layout.staging(), layout.settings(), layout.all_downloads()] {
            fs::ensure_dir(&dir)?;
        }
        global
    } else {
        Global::read(ctx)?
    };
    let root = global.layout.root();
    fs::ensure_dir(root).map_err(Failure::from)?;
    let root = fs::canonicalize(root).map_err(Failure::from)?;
    let known: Vec<Utf8PathBuf> = Provider::SELECTABLE
        .iter()
        .map(|provider| global.home.join(provider.user_skills_dir()))
        .map(known_agent_folder)
        .collect();
    let mut result: Vec<Utf8PathBuf> = vec![root];
    for folder in global
        .agent_folders()
        .into_iter()
        .filter(|folder| folder.chosen)
    {
        if fs::ensure_dir(&folder.dir).is_err() {
            continue;
        }
        let Ok(real) = fs::canonicalize(&folder.dir) else {
            continue;
        };
        if known.contains(&real) && !result.contains(&real) {
            result.push(real);
        }
    }
    Ok(result)
}

fn known_agent_folder(path: Utf8PathBuf) -> Utf8PathBuf {
    if matches!(fs::read_symlink(&path), Ok(fs::SymlinkTarget::Target(_))) {
        return path;
    }
    fs::canonicalize(&path).unwrap_or(path)
}

/// What one folder needs, or why it could not be looked at.
pub(super) type FolderPlan = (Utf8PathBuf, Result<LinkPlan, fs::Error>);

impl Global {
    pub(super) fn has_global_agent_link(&self, id: &str) -> bool {
        self.agent_folders().iter().any(|folder| match read_folder(&folder.dir) {
            Ok(found) => matches!(found.get(id), Some(Found::Link(target)) if target.starts_with(self.layout.root())),
            // It proves nothing about the name. A link that is there goes
            // with the next command that can read the folder.
            Err(_) => false,
        })
    }

    pub(super) fn agent_versions(&self) -> Option<Vec<(String, String)>> {
        let mut used = Vec::new();
        for folder in self.agent_folders() {
            let found = match read_folder(&folder.dir) {
                Ok(found) => found,
                Err(_) => return None,
            };
            for (_name, item) in found {
                let Found::Link(target) = item else {
                    continue;
                };
                if !target.starts_with(self.layout.all_downloads()) {
                    continue;
                }
                let Some(commit) = target
                    .file_name()
                    .filter(|commit| crate::domain::skill::is_commit(commit))
                else {
                    continue;
                };
                if let Some(id) = target.parent().and_then(Utf8Path::file_name) {
                    used.push((id.to_owned(), commit.to_owned()));
                }
            }
        }
        Some(used)
    }

    /// The folders of the agents. Two that lead to the same place are one,
    /// chosen if any agent of it is.
    #[must_use]
    pub fn agent_folders(&self) -> Vec<AgentFolder> {
        let mut folders: Vec<(Utf8PathBuf, AgentFolder)> = Vec::new();
        for provider in Provider::SELECTABLE {
            let dir = self.home.join(provider.user_skills_dir());
            let real = fs::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
            let chosen = self.config.providers.contains(&provider);
            match folders.iter_mut().find(|(known, _)| *known == real) {
                Some((_, folder)) => folder.chosen |= chosen,
                None => folders.push((real, AgentFolder { dir, chosen })),
            }
        }
        folders.into_iter().map(|(_, folder)| folder).collect()
    }

    /// Make the folder of each chosen agent equal to the skills on disk, take
    /// the links of ivar out of the others, and link the global instructions. What could not be done comes
    /// back as issues; one skill or agent never stops the others.
    ///
    /// Only call this on a `Global` opened with [`Global::write`]: it changes
    /// the folders of the agents, and the lock is what keeps two commands
    /// from doing so at once.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] only if the skills cannot be listed: without the
    /// list, any change would remove links for nothing.
    pub fn link(&self) -> Result<Vec<Issue>, Failure> {
        let (plans, mut issues) = self.plan_agents()?;
        issues.extend(self.apply_plans(plans));
        issues.extend(self.link_instructions());
        Ok(issues)
    }

    /// Save provider choices only after link planning succeeds, then apply
    /// the plan made for those choices.
    pub fn configure_and_link(
        &mut self,
        config: crate::domain::global::GlobalConfig,
    ) -> Result<Vec<Issue>, Failure> {
        let previous = std::mem::replace(&mut self.config, config.clone());
        let planned = self.plan_agents();
        self.config = previous;
        let (plans, mut issues) = planned?;
        self.configure(config)?;
        issues.extend(self.apply_plans(plans));
        issues.extend(self.link_instructions());
        Ok(issues)
    }

    fn apply_plans(&self, plans: Vec<FolderPlan>) -> Vec<Issue> {
        let mut issues = Vec::new();
        for (dir, plan) in plans {
            let failed = match plan {
                Ok(plan) => apply(&dir, &plan).err(),
                Err(error) => Some(error),
            };
            if let Some(error) = failed {
                issues.push(folder_failed(&dir, error));
            }
        }
        issues
    }

    /// What each folder needs, without changing anything on disk. The issues
    /// are the skills a link takes away, then one for each name something of
    /// the person holds.
    ///
    /// # Errors
    ///
    /// Returns [`Failure`] if the skills cannot be listed.
    pub(super) fn plan_agents(&self) -> Result<(Vec<FolderPlan>, Vec<Issue>), Failure> {
        let skills = self.skills()?;
        let scan = self
            .scan(&skills)
            .unwrap_or_else(|failure| self.nothing_read(&skills, &failure));
        Ok(self.plan_for(&skills, &scan))
    }

    /// The [`Scan`] of a `downloads/` that cannot be listed. Nothing is known
    /// about any version, which is not the same as there being none.
    fn nothing_read(&self, skills: &GlobalSkills, failure: &Failure) -> Scan {
        let downloads = self.layout.all_downloads();
        let linked = self
            .agent_folders()
            .into_iter()
            // A folder that cannot be read gets no plan, so it loses no link.
            .filter_map(|folder| read_folder(&folder.dir).ok())
            .flatten()
            .filter_map(|(name, found)| match found {
                Found::Link(target) if target.starts_with(&downloads) => Some(name),
                _ => None,
            });
        let unread = skills
            .skills
            .iter()
            .filter(|skill| matches!(skill.source, crate::domain::skill::Source::External(_)))
            .map(|skill| skill.id.to_string())
            .chain(linked)
            .map(|id| (id, failure.clone()))
            .collect();
        Scan {
            versions: Vec::new(),
            unread,
            unlisted: true,
        }
    }

    /// [`Global::plan_agents`] for a command that already read the skills and
    /// their downloads.
    pub(super) fn plan_for(
        &self,
        skills: &GlobalSkills,
        scan: &Scan,
    ) -> (Vec<FolderPlan>, Vec<Issue>) {
        let (wanted, mut issues) = self.wanted(skills, scan);
        let nothing = BTreeMap::new();
        let mut plans = Vec::new();
        for folder in self.agent_folders() {
            let wanted = if folder.chosen { &wanted } else { &nothing };
            let plan = read_folder(&folder.dir).map(|mut found| {
                let names: Vec<String> = found.keys().cloned().collect();
                claim_names(&mut found, wanted.keys(), |name| {
                    held_by(&folder.dir, &names, name)
                });
                plan_links(self.layout.root(), wanted, &found)
            });
            plans.push((folder.dir, plan));
        }
        for (dir, plan) in &plans {
            for name in plan.iter().flat_map(|plan| &plan.taken) {
                issues.push(name_taken(name, &dir.join(name)));
            }
        }
        (plans, issues)
    }

    /// What every chosen agent should have, and the skills that cannot be
    /// installed.
    fn wanted(&self, skills: &GlobalSkills, scan: &Scan) -> (BTreeMap<String, Wanted>, Vec<Issue>) {
        let mut wanted = BTreeMap::new();
        let mut issues = Vec::new();
        let changed = scan.changed(skills);
        let unread = self.unread_in_use(skills, scan);
        for (id, failure) in &unread {
            issues.push(if scan.unlisted {
                Issue::downloads_unlisted(id, &self.layout.all_downloads(), failure)
            } else {
                Issue::download_unreadable(id, &self.layout.downloads(id), failure)
            });
        }
        for skill in &skills.skills {
            let id = skill.id.as_str();
            if self.config.disabled.contains(id) {
                continue;
            }
            // What cannot be read is no ground to move or remove a link.
            if unread.contains_key(id)
                && (matches!(skill.source, crate::domain::skill::Source::External(_))
                    || self.links_into_downloads(id))
            {
                wanted.insert(id.to_owned(), Wanted::AsItIs);
                continue;
            }
            let altered = changed.get(id);
            let Some(content) = self.content(skill, scan, &changed) else {
                wanted.insert(id.to_owned(), Wanted::AsItIs);
                continue;
            };
            match inside(&content) {
                Inside::Yes => {
                    let matching = scan
                        .pinned(skill)
                        .is_some_and(|version| version.dir == content);
                    if altered.is_some() && !matching {
                        issues.push(Issue::changed(id, &content));
                    }
                    wanted.insert(id.to_owned(), Wanted::Link(content))
                }
                Inside::Missing => wanted.insert(id.to_owned(), Wanted::AsItIs),
                Inside::No(why) => {
                    issues.push(unsafe_link(id, &why));
                    None
                }
            };
        }
        // A skill whose SKILL.md an edit broke keeps the link it had.
        for (name, _) in &skills.unreadable {
            if self.config.disabled.contains(name) {
                continue;
            }
            if matches!(inside(&self.layout.skill(name)), Inside::Yes) {
                wanted.insert(name.clone(), Wanted::AsItIs);
            }
        }
        // An orphan an agent links to may hold changes: its link stays.
        for id in unread.into_keys() {
            if !self.config.disabled.contains(&id)
                && !skills.skills.iter().any(|skill| skill.id.as_str() == id)
            {
                wanted.insert(id, Wanted::AsItIs);
            }
        }
        for (id, dir) in changed {
            if !skills.skills.iter().any(|skill| skill.id.as_str() == id)
                && !self.config.disabled.contains(&id)
                && matches!(inside(&dir), Inside::Yes)
            {
                issues.push(Issue::changed(&id, &dir));
                wanted.insert(id, Wanted::Link(dir));
            }
        }
        (wanted, issues)
    }
}

enum Inside {
    /// A real folder, and no link of it leaves it.
    Yes,
    /// Nothing there: not on this machine yet.
    Missing,
    /// Not safe to link, and why.
    No(UnsafeCause),
}

enum UnsafeCause {
    Escapes(Utf8PathBuf),
    Other(String),
}

fn inside(dir: &Utf8Path) -> Inside {
    match fs::read_symlink(dir) {
        Ok(fs::SymlinkTarget::Absent) => return Inside::Missing,
        Ok(fs::SymlinkTarget::NotASymlink) => {}
        Ok(fs::SymlinkTarget::Target(_)) => {
            return Inside::No(UnsafeCause::Other("it is a link, not a folder".to_owned()));
        }
        Err(error) => return Inside::No(UnsafeCause::Other(Failure::from(error).what)),
    }
    match fs::is_real_dir(dir) {
        Ok(true) => {}
        Ok(false) => return Inside::No(UnsafeCause::Other("it is not a folder".to_owned())),
        Err(error) => return Inside::No(UnsafeCause::Other(Failure::from(error).what)),
    }
    match fs::links_stay_inside(dir) {
        Ok(()) => Inside::Yes,
        Err(fs::Error::EscapingLink { path }) => Inside::No(UnsafeCause::Escapes(path)),
        Err(error) => Inside::No(UnsafeCause::Other(Failure::from(error).what)),
    }
}

/// What a folder has, by name. Empty when it does not exist.
fn read_folder(dir: &Utf8Path) -> Result<BTreeMap<String, Found>, fs::Error> {
    let mut found = BTreeMap::new();
    if !fs::exists(dir)? {
        // Absent: the first change creates it.
        return Ok(found);
    }
    for entry in fs::read_dir(dir)? {
        let name = entry.file_name().unwrap_or_default().to_owned();
        match fs::read_symlink(&entry)? {
            fs::SymlinkTarget::Absent => {}
            fs::SymlinkTarget::NotASymlink => {
                found.insert(name, Found::Other);
            }
            fs::SymlinkTarget::Target(target) => {
                found.insert(name, Found::Link(target));
            }
        }
    }
    Ok(found)
}

/// Which of `names` is the entry that `<dir>/<name>` reaches. On a disk that
/// ignores case that is another spelling of the same name; elsewhere there
/// is nothing at `<dir>/<name>` and so no answer. An entry that cannot be
/// inspected is no answer either; the step that touches it reports why.
fn held_by(dir: &Utf8Path, names: &[String], name: &str) -> Option<String> {
    let here = dir.join(name);
    if matches!(
        fs::read_symlink(&here),
        Ok(fs::SymlinkTarget::Absent) | Err(_)
    ) {
        return None;
    }
    names
        .iter()
        .find(|known| fs::is_same_entry(&dir.join(known.as_str()), &here).unwrap_or(false))
        .cloned()
}

/// Let the disk decide whether two names are one: an entry of `found` that
/// `holder` says is the one at a wanted name moves to that name. Something of
/// the person then shows up as taken, and a link of ivar is replaced without
/// the old name being unlinked afterwards.
fn claim_names<'a>(
    found: &mut BTreeMap<String, Found>,
    wanted: impl Iterator<Item = &'a String>,
    holder: impl Fn(&str) -> Option<String>,
) {
    for name in wanted {
        if found.contains_key(name) {
            continue;
        }
        if let Some(old) = holder(name)
            && let Some(entry) = found.remove(&old)
        {
            found.insert(name.clone(), entry);
        }
    }
}

/// Do every step, whatever happens to the one before. The first error is the
/// one that is reported.
pub(super) fn apply(dir: &Utf8Path, plan: &LinkPlan) -> Result<(), fs::Error> {
    let mut first = None;
    for step in &plan.steps {
        let done = match step {
            LinkStep::Link { name, target } => {
                fs::ensure_dir(dir).and_then(|()| fs::replace_symlink(target, &dir.join(name)))
            }
            LinkStep::Unlink { name } => fs::remove_file(&dir.join(name)),
        };
        if let Err(error) = done {
            first.get_or_insert(error);
        }
    }
    first.map_or(Ok(()), Err)
}

fn unsafe_link(id: &str, cause: &UnsafeCause) -> Issue {
    let why = match cause {
        UnsafeCause::Escapes(path) => format!("the link `{path}` leads outside the skill"),
        UnsafeCause::Other(cause) => cause.clone(),
    };
    Issue {
        code: "skill.global.unsafe_link",
        subject: id.to_owned(),
        what: format!("`{id}` is not installed: {why}"),
        fix: "Put what the link points to inside the skill".to_owned(),
    }
}

fn name_taken(id: &str, path: &Utf8Path) -> Issue {
    Issue {
        code: "skill.global.name_taken",
        subject: id.to_owned(),
        what: format!(
            "`{path}` is something ivar did not install, so it stays and this agent does not get the global skill"
        ),
        fix: "Move or remove it, then run `ivar skill sync -g`".to_owned(),
    }
}

pub(super) fn folder_failed(dir: &Utf8Path, error: fs::Error) -> Issue {
    Issue {
        code: "skill.global.folder_failed",
        subject: dir.to_string(),
        what: format!(
            "could not update the skills in `{dir}`: {}",
            Failure::from(error).what
        ),
        fix: "Run `ivar skill sync -g` once the folder can be written, outside a session if one is open".to_owned(),
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/agents.rs"]
mod tests;
