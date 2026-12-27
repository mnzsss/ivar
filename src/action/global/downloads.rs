//! Keep the immutable content named by a global skill pointer.

use std::collections::BTreeMap;

use camino::{Utf8Path, Utf8PathBuf};

use crate::action::skill::download::Downloads;
use crate::domain::global::GlobalSkill;
use crate::domain::skill::is_commit;
use crate::domain::skill::{ExternalRef, Source};
use crate::error::Failure;
use crate::infra::{fs, hash};
use crate::store::global::GlobalSkills;

#[derive(Default)]
pub(super) struct GitHub {
    pub(super) downloads: Downloads,
    heads: BTreeMap<(String, String), Result<String, Failure>>,
}

#[derive(Debug, Clone)]
pub(super) struct Version {
    pub(super) id: String,
    pub(super) commit: String,
    pub(super) dir: Utf8PathBuf,
    pub(super) path: Option<String>,
    pub(super) changed: bool,
}

use super::{Global, Issue};

/// What `downloads/` holds. Reading it hashes every version, so a command
/// reads it once and passes it on, and again only after changing what is there.
#[derive(Default)]
pub(super) struct Scan {
    pub(super) versions: Vec<Version>,
    /// The skills whose folder of `downloads/` could not be read, and why.
    /// Nothing is known about their versions, so a command that needs one of
    /// them must report this rather than act as if it were not there.
    pub(super) unread: BTreeMap<String, Failure>,
    /// Whether `downloads/` itself could not be listed, so the fix is there
    /// and not in the folder of a skill, which may not exist.
    pub(super) unlisted: bool,
}

impl Scan {
    /// The changed content of each skill that has some: the pinned version if
    /// that one is changed, else the first changed one.
    pub(super) fn changed(&self, skills: &GlobalSkills) -> BTreeMap<String, Utf8PathBuf> {
        let mut changed = BTreeMap::new();
        for skill in &skills.skills {
            if let Source::External(source) = &skill.source
                && let Some(sha) = &source.sha
                && let Some(version) = self.versions.iter().find(|version| {
                    version.changed && skill.id.as_str() == version.id && version.commit == *sha
                })
            {
                changed.insert(skill.id.to_string(), version.dir.clone());
            }
        }
        for version in self.versions.iter().filter(|version| version.changed) {
            changed
                .entry(version.id.clone())
                .or_insert_with(|| version.dir.clone());
        }
        changed
    }

    /// The version a pointer names: its commit, taken from its folder. `None`
    /// for a skill of the person's own.
    pub(super) fn pinned(&self, skill: &GlobalSkill) -> Option<&Version> {
        let Source::External(source) = &skill.source else {
            return None;
        };
        let sha = source.sha.as_deref()?;
        self.versions.iter().find(|version| {
            version.id == skill.id.as_str()
                && version.commit == sha
                && version.path.as_deref() == Some(source.path.as_str())
        })
    }

    /// Why this machine lacks the version of a skill from GitHub: its pointer
    /// names none, or the one it names is not here. `changed` is what
    /// [`Scan::changed`] gave.
    pub(super) fn missing(
        &self,
        skill: &GlobalSkill,
        changed: &BTreeMap<String, Utf8PathBuf>,
    ) -> Option<Issue> {
        let Source::External(source) = &skill.source else {
            return None;
        };
        let id = skill.id.as_str();
        if source.sha.as_deref().is_none_or(|sha| !is_commit(sha)) {
            return Some(Issue::unpinned(id, &source.repo));
        }
        let absent = !changed.contains_key(id)
            && !self.unread.contains_key(id)
            && self.pinned(skill).is_none();
        absent.then(|| Issue::not_downloaded(id))
    }
}

impl Global {
    /// The folder an agent reads `skill` from: the version the person changed
    /// here, else the one the pointer names, else their own folder. `None` when
    /// the version the pointer names is not on this machine.
    pub(super) fn content(
        &self,
        skill: &GlobalSkill,
        scan: &Scan,
        changed: &BTreeMap<String, Utf8PathBuf>,
    ) -> Option<Utf8PathBuf> {
        let id = skill.id.as_str();
        changed.get(id).cloned().or_else(|| match skill.source {
            Source::Authored => Some(self.layout.skill(id)),
            Source::External(_) => scan.pinned(skill).map(|version| version.dir.clone()),
        })
    }

    /// The part of [`Scan::unread`] that something on this machine uses: a
    /// skill of the repository, a choice to disable it, or an agent's link.
    pub(super) fn unread_in_use(
        &self,
        skills: &GlobalSkills,
        scan: &Scan,
    ) -> BTreeMap<String, Failure> {
        let mut unread = scan.unread.clone();
        unread.retain(|id, _| {
            skills.has(id) || self.config.disabled.contains(id) || self.links_into_downloads(id)
        });
        unread
    }

    /// Whether an agent has a link to a version of `id`.
    pub(super) fn links_into_downloads(&self, id: &str) -> bool {
        // A folder that cannot be read may hold one, so doubt says it does.
        self.agent_versions()
            .is_none_or(|used| used.iter().any(|(used, _)| self.same_download_id(used, id)))
    }

    /// Read `downloads/`. `skills` says which skill each folder belongs to.
    pub(super) fn scan(&self, skills: &GlobalSkills) -> Result<Scan, Failure> {
        let mut result = Vec::new();
        let mut unread = BTreeMap::new();
        let root = self.layout.all_downloads();
        match fs::read_symlink(&root)? {
            fs::SymlinkTarget::Absent | fs::SymlinkTarget::Target(_) => return Ok(Scan::default()),
            fs::SymlinkTarget::NotASymlink => {}
        }
        let ids: Vec<String> = skills
            .skills
            .iter()
            .map(|skill| skill.id.to_string())
            .chain(skills.unreadable.iter().map(|(id, _)| id.clone()))
            .collect();
        for id_dir in fs::read_dir(&root)? {
            let folder = id_dir.file_name().unwrap_or_default();
            if !fs::is_real_dir(&id_dir).unwrap_or(false) {
                continue;
            }
            let id = owner(folder, &ids, |id| self.same_download_id(id, folder));
            // One folder that cannot be read is not the others' problem, so
            // it is set aside under its skill instead of stopping the scan.
            let entries = match fs::read_dir(&id_dir) {
                Ok(entries) => entries,
                Err(error) => {
                    unread.insert(id.to_owned(), Failure::from(error));
                    continue;
                }
            };
            for entry in entries {
                let commit = entry.file_name().unwrap_or_default().to_owned();
                if !is_commit(&commit) {
                    continue;
                }
                match fs::is_real_dir(&entry) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(error) => {
                        unread.insert(id.to_owned(), Failure::from(error));
                        continue;
                    }
                }
                let (path, changed) = inspect(&entry, &id_dir.join(format!("{commit}.hash")));
                result.push(Version {
                    id: id.to_owned(),
                    dir: self.layout.download(id, &commit),
                    commit,
                    path,
                    changed,
                });
            }
        }
        result.sort_by(|a, b| (&a.id, &a.commit).cmp(&(&b.id, &b.commit)));
        Ok(Scan {
            versions: result,
            unread,
            unlisted: false,
        })
    }

    pub(super) fn repin(&self, id: &str, source: &ExternalRef) -> Result<(), Failure> {
        let file = self.layout.skill(id).join("SKILL.md");
        let Some(text) = fs::read_text(&file)? else {
            return Err(Failure::blocked(
                "skill.missing_file",
                format!("the folder of skill `{id}` has no SKILL.md"),
            ));
        };
        let text = crate::store::global::repin(&text, source).map_err(Failure::from)?;
        let stage = fs::TempDir::new_in(&self.layout.staging())?;
        fs::write_text(&stage.path().join("SKILL.md"), &text)?;
        fs::rename(&stage.path().join("SKILL.md"), &file)?;
        Ok(())
    }

    pub(super) fn follow(
        &self,
        ctx: &super::Ctx,
        github: &mut GitHub,
        id: &str,
        source: &ExternalRef,
    ) -> Result<Option<ExternalRef>, Failure> {
        let key = (source.repo.clone(), source.git_ref.clone());
        let commit = github
            .heads
            .entry(key)
            .or_insert_with(|| ctx.resolve_commit(&source.repo, &source.git_ref))
            .clone()?;
        self.download(ctx, &mut github.downloads, id, source, &commit)?;
        if source.sha.as_deref() == Some(&commit) {
            return Ok(None);
        }
        let mut next = source.clone();
        next.sha = Some(commit);
        Ok(Some(next))
    }

    pub(super) fn discard(&self, id: &str, commit: &str) -> Result<(), Failure> {
        let dir = self.layout.download(id, commit);
        let stage = fs::TempDir::new_in(&self.layout.staging())?;
        if fs::read_symlink(&dir)? != fs::SymlinkTarget::Absent {
            fs::rename(&dir, &stage.path().join("version"))?;
        }
        let _ = fs::remove_path(&self.layout.download_hash(id, commit));
        let _ = fs::remove_empty_dir(&self.layout.downloads(id));
        Ok(())
    }

    pub(super) fn prune(&self) -> Result<(), Failure> {
        let skills = self.skills()?;
        let scan = self.scan(&skills)?;
        let (plans, _) = self.plan_for(&skills, &scan);
        if plans.iter().any(|(_, p)| p.is_err()) {
            return Ok(());
        }
        let Some(agent_used) = self.agent_versions() else {
            return Ok(());
        };
        let mut done = Ok(());
        for v in &scan.versions {
            let mut in_use = skills.unreadable.iter().any(|(id, _)| *id == v.id);
            for skill in &skills.skills {
                if skill.id.as_str() != v.id {
                    continue;
                }
                match &skill.source {
                    // Until the version the pointer names is here, any other
                    // may be the only one this machine can offer.
                    Source::External(_) => {
                        in_use |= scan
                            .pinned(skill)
                            .is_none_or(|pinned| pinned.commit == v.commit)
                    }
                    Source::Authored => {}
                }
            }
            in_use |= agent_used
                .iter()
                .any(|(id, commit)| self.same_download_id(id, &v.id) && commit == &v.commit);
            if !v.changed && !in_use {
                done = done.and(self.discard(&v.id, &v.commit));
            }
        }
        done.and(self.prune_orphan_hashes())
    }

    fn prune_orphan_hashes(&self) -> Result<(), Failure> {
        let root = self.layout.all_downloads();
        if !fs::is_real_dir(&root).unwrap_or(false) {
            return Ok(());
        }
        let mut done = Ok(());
        for id_dir in fs::read_dir(&root)? {
            if !fs::is_real_dir(&id_dir).unwrap_or(false) {
                continue;
            }
            let id = id_dir.file_name().unwrap_or_default();
            let Ok(entries) = fs::read_dir(&id_dir) else {
                continue;
            };
            for entry in entries {
                let Some(name) = entry.file_name() else {
                    continue;
                };
                let Some(commit) = name.strip_suffix(".hash") else {
                    continue;
                };
                if !is_commit(commit) {
                    continue;
                }
                let removed = match fs::read_symlink(&self.layout.download(id, commit)) {
                    Ok(fs::SymlinkTarget::Absent) => fs::remove_path(&entry),
                    Ok(_) => Ok(()),
                    Err(error) => Err(error),
                };
                done = done.and(removed.map_err(Failure::from));
            }
            let _ = fs::remove_empty_dir(&id_dir);
        }
        done
    }

    fn same_download_id(&self, left: &str, right: &str) -> bool {
        // The disk cannot be asked while `downloads/` cannot be read.
        left == right
            || fs::is_same_entry(&self.layout.downloads(left), &self.layout.downloads(right))
                .unwrap_or(false)
    }

    pub(super) fn download(
        &self,
        ctx: &super::Ctx,
        downloads: &mut Downloads,
        id: &str,
        source: &ExternalRef,
        commit: &str,
    ) -> Result<(), Failure> {
        let target = self.layout.download(id, commit);
        let hash_file = self.layout.download_hash(id, commit);
        let existing = fs::read_symlink(&target)?;
        if matches!(existing, fs::SymlinkTarget::Target(_)) {
            return Err(unsafe_download(id, &target, "is a symbolic link"));
        }
        if existing == fs::SymlinkTarget::NotASymlink && !fs::is_real_dir(&target)? {
            return Err(unsafe_download(id, &target, "is not a folder"));
        }
        let replace = existing != fs::SymlinkTarget::Absent;
        if replace {
            let (path, changed) = inspect(&target, &hash_file);
            if changed || path.as_deref() == Some(source.path.as_str()) {
                return Ok(());
            }
        } else if matches!(fs::read_symlink(&hash_file)?, fs::SymlinkTarget::Target(_)) {
            return Err(unsafe_download(id, &hash_file, "is a symbolic link"));
        }
        let stage = fs::TempDir::new_in(&self.layout.staging())?;
        let staged = stage.path().join("content");
        let digest = stage_download(ctx, downloads, id, source, commit, &staged)?;
        fs::ensure_dir(&self.layout.downloads(id))?;
        if replace {
            fs::rename(&target, &stage.path().join("old-content"))?;
        }
        fs::write_text(&hash_file, &format!("{digest}\n{}\n", source.path))?;
        fs::swap_into_place(&staged, &target)?;
        Ok(())
    }

    pub(crate) fn profile_download(
        &self,
        ctx: &super::Ctx,
        id: &str,
        source: &ExternalRef,
        download: bool,
    ) -> Result<Utf8PathBuf, Failure> {
        let commit = source
            .sha
            .as_deref()
            .filter(|sha| is_commit(sha))
            .ok_or_else(|| {
                Failure::blocked("profile.state_conflict", "skill pointer is not pinned")
            })?;
        let conflict = || {
            Failure::blocked(
                "profile.state_conflict",
                format!("skill `{id}` has no intact pinned download"),
            )
        };
        let confined = |path: &Utf8Path| {
            let relative = path
                .strip_prefix(self.layout.root())
                .map_err(|_| conflict())?;
            crate::store::harness_profile::state::confined(self.layout.root(), relative.as_str())
                .map_err(|_| conflict())
        };
        let intact = |target: &Utf8Path, hash: &Utf8Path| {
            if !confined(target).is_ok_and(|meta| meta.is_some_and(|m| m.is_dir()))
                || !confined(hash).is_ok_and(|meta| meta.is_some_and(|m| m.is_file()))
                || target.canonicalize_utf8().as_deref().ok() != Some(target)
                || hash.canonicalize_utf8().as_deref().ok() != Some(hash)
            {
                return false;
            }
            let (path, changed) = inspect(target, hash);
            !changed && path.as_deref() == Some(source.path.as_str())
        };

        let key = serde_json::to_vec(&(source.repo.as_str(), commit, source.path.as_str()))
            .map_err(|_| conflict())?;
        let root = self.layout.root().join("profile/downloads");
        let bundle = root.join(hash::bytes(&key));
        let target = bundle.join("content");
        let hash_file = bundle.join("content.hash");
        if confined(&bundle)?.is_some() {
            return intact(&target, &hash_file)
                .then_some(target)
                .ok_or_else(conflict);
        }

        let legacy = self.layout.download(id, commit);
        if intact(&legacy, &self.layout.download_hash(id, commit)) {
            return Ok(legacy);
        }
        if !download {
            return Err(conflict());
        }

        // The legacy cache may be the target of a native skill link. Publish
        // fetched content and its hash together under a profile-only key.
        let stage = fs::TempDir::new_in(&root)?;
        let staged = stage.path().join("download");
        fs::ensure_dir(&staged)?;
        let digest = stage_download(
            ctx,
            &mut Downloads::default(),
            id,
            source,
            commit,
            &staged.join("content"),
        )?;
        fs::write_text(
            &staged.join("content.hash"),
            &format!("{digest}\n{}\n", source.path),
        )?;
        fs::rename(&staged, &bundle)?;
        Ok(target)
    }

    pub(super) fn write_pointer(&self, id: &str, source: &ExternalRef) -> Result<(), Failure> {
        let stage = fs::TempDir::new_in(&self.layout.staging())?;
        let skill = stage.path().join(id);
        fs::ensure_dir(&skill)?;
        let text = crate::store::global::pointer(id, source).map_err(Failure::from)?;
        fs::write_text(&skill.join("SKILL.md"), &text)?;
        fs::rename(&skill, &self.layout.skill(id))?;
        Ok(())
    }
}

fn stage_download(
    ctx: &super::Ctx,
    downloads: &mut Downloads,
    id: &str,
    source: &ExternalRef,
    commit: &str,
    staged: &Utf8Path,
) -> Result<String, Failure> {
    let extracted = downloads.get(ctx, &source.repo, commit)?;
    let repo_root = crate::action::skill::find_repo_root(extracted);
    let skill_dir = if source.path.is_empty() || source.path == "." {
        repo_root.clone()
    } else {
        repo_root.join(&source.path)
    };
    if !fs::is_file(&skill_dir.join("SKILL.md"))? {
        return Err(Failure::blocked(
            "skill.global.path_not_found",
            format!(
                "`{}` has no skill at `{}` in commit {commit}",
                source.repo, source.path
            ),
        )
        .expected("the folder the skill was added from")
        .actual("it was moved or deleted in the repository"));
    }
    fs::copy_dir_within(&skill_dir, staged, &repo_root).map_err(|error| copy_failure(id, error))?;
    hash::contents(staged).map_err(|error| {
        let cause = match Failure::from(error) {
            failure if failure.code == "hash.walk_failed" => {
                format!("{}: {}", failure.what, failure.actual.unwrap_or_default())
            }
            failure => failure.what,
        };
        Failure::failed(
            "skill.add.copy_failed",
            format!("could not copy skill `{id}`: {cause}"),
        )
    })
}

/// What `hash_file` records of the version in `dir`: the folder of the
/// repository it came from, and whether its content changed since. Doubt
/// counts as a change.
fn inspect(dir: &Utf8Path, hash_file: &Utf8Path) -> (Option<String>, bool) {
    let recorded = match fs::read_symlink(hash_file) {
        Ok(fs::SymlinkTarget::NotASymlink) => fs::read_text(hash_file).ok().flatten(),
        _ => None,
    };
    let mut lines = recorded.as_deref().unwrap_or("").lines();
    let expected = lines.next();
    let path = lines.next().map(str::to_owned);
    // The hash follows links, so one that leads out is refused before it.
    let whole = fs::links_stay_inside(dir).is_ok()
        && expected.is_some_and(|want| hash::contents(dir).is_ok_and(|actual| actual == want));
    (path, !whole)
}

/// The skill a folder of `downloads/` belongs to, or else the folder's name.
/// `same_entry` says whether `downloads/<id>` is that folder: a disk that
/// ignores case has one folder for two spellings.
fn owner<'a>(folder: &'a str, ids: &'a [String], same_entry: impl Fn(&str) -> bool) -> &'a str {
    if ids.iter().any(|id| id == folder) {
        return folder;
    }
    ids.iter()
        .find(|id| same_entry(id))
        .map_or(folder, String::as_str)
}

fn copy_failure(id: &str, error: fs::Error) -> Failure {
    Failure::failed(
        "skill.add.copy_failed",
        format!("could not copy skill `{id}`: {}", Failure::from(error).what),
    )
}

fn unsafe_download(id: &str, path: &Utf8Path, reason: &str) -> Failure {
    Failure::failed(
        "skill.add.copy_failed",
        format!("could not copy skill `{id}`: downloaded path `{path}` {reason}"),
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/action/global/downloads.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/action/global/downloads_unlisted.rs"]
mod unlisted_tests;
