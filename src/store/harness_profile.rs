//! Read the portable assets from a single pinned Git tree.

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

use camino::Utf8Path;
use git2::{Oid, Repository, Tree, TreeEntry};

use crate::domain::harness_profile::{
    BLOB_LIMIT, MANIFEST_LIMIT, MANIFEST_PATH, ProfileManifest, parse_manifest, validation,
};
use crate::domain::name::RepoName;
use crate::domain::sanitize::find_secrets;
use crate::domain::skill::is_commit;
use crate::error::Failure;

pub mod receipt;
pub mod state;

const DIRECTORY: i32 = 0o040000;
const REGULAR: i32 = 0o100644;
const EXECUTABLE: i32 = 0o100755;
const SYMLINK: i32 = 0o120000;
const MIN_SIZE: usize = 4096;
const SKILL_LIMIT: usize = 512 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum ProfileAsset {
    Directory,
    File { bytes: Vec<u8>, executable: bool },
    Symlink { target: String },
}

#[derive(Debug)]
pub struct ProfileRevision {
    pub oid: String,
    pub manifest: ProfileManifest,
    pub assets: BTreeMap<String, ProfileAsset>,
}

fn failure(code: &'static str, message: impl Into<String>) -> Failure {
    Failure::blocked(code, message)
}

pub(crate) fn invalid(asset: &str, class: &str) -> Failure {
    failure(
        "profile.invalid_asset",
        format!("{}: {class}", asset.escape_debug()),
    )
}

pub(crate) fn git(repo: &Utf8Path) -> Command {
    let mut command = Command::new("git");
    command
        .args(["--no-replace-objects", "--git-dir"])
        .arg(repo.join(".git"))
        .args([
            "--work-tree",
            repo.as_str(),
            "-C",
            repo.as_str(),
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "core.fsmonitor=false",
        ])
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_ALLOW_PROTOCOL", "")
        .env("GIT_OPTIONAL_LOCKS", "0");
    command
}

/// Read the complete portable selection at a pinned local Git revision.
///
/// # Errors
///
/// Refuses unreadable or ambiguous revisions and malformed or non-portable assets.
pub fn read_revision(repo: &Utf8Path, rev: &str) -> Result<ProfileRevision, Failure> {
    let pinned = Pinned::open(repo, rev)?;
    let manifest = pinned
        .manifest()?
        .ok_or_else(|| invalid(MANIFEST_PATH, "missing"))?;
    let assets = pinned.assets(&manifest, &BTreeMap::new())?;
    Ok(ProfileRevision {
        oid: pinned.oid.to_string(),
        manifest,
        assets,
    })
}

pub(crate) struct Pinned {
    repo: Repository,
    pub(crate) oid: Oid,
}

impl Pinned {
    pub(crate) fn open(path: &Utf8Path, rev: &str) -> Result<Self, Failure> {
        let refused = || {
            failure(
                "profile.invalid_revision",
                "cannot resolve an unambiguous local commit",
            )
        };
        if rev.is_empty() || rev.contains("://") || rev.contains(':') {
            return Err(refused());
        }
        let output = git(path)
            .args([
                "-c",
                "core.warnAmbiguousRefs=true",
                "rev-parse",
                "--verify",
                "--end-of-options",
            ])
            .arg(format!("{rev}^{{commit}}"))
            .output()
            .map_err(|_| refused())?;
        if !output.status.success() || !output.stderr.is_empty() {
            return Err(refused());
        }
        let oid = Oid::from_str(
            std::str::from_utf8(&output.stdout)
                .map_err(|_| refused())?
                .trim(),
        )
        .map_err(|_| refused())?;
        let repo = Repository::open(path).map_err(|_| refused())?;
        Ok(Self { repo, oid })
    }

    fn tree(&self) -> Result<Tree<'_>, Failure> {
        self.repo
            .find_commit(self.oid)
            .and_then(|commit| commit.tree())
            .map_err(|_| {
                failure(
                    "profile.invalid_revision",
                    "cannot read the pinned commit tree",
                )
            })
    }

    pub(crate) fn manifest(&self) -> Result<Option<ProfileManifest>, Failure> {
        self.file(&self.tree()?, MANIFEST_PATH, MANIFEST_LIMIT)?
            .map(|(bytes, _)| {
                parse_manifest(&bytes).map_err(|error| invalid(MANIFEST_PATH, &error.to_string()))
            })
            .transpose()
    }

    pub(crate) fn skill_folders(&self) -> Result<BTreeMap<RepoName, String>, Failure> {
        let root = self.tree()?;
        let Some(skills) = root.get_name("skills") else {
            return Ok(BTreeMap::new());
        };
        let tree = self.subtree(&skills, "skills")?;
        let mut checked = BTreeMap::new();
        for entry in &tree {
            if entry.name_bytes().starts_with(b".")
                || matches!(entry.filemode_raw(), REGULAR | EXECUTABLE)
            {
                continue;
            }
            let name = entry
                .name()
                .map_err(|_| invalid("skills", "non-UTF-8 name"))?;
            if entry.filemode_raw() != DIRECTORY {
                return Err(invalid(
                    &format!("skills/{name}"),
                    "invalid skill root mode",
                ));
            }
            let id = RepoName::new(name).map_err(|_| invalid("skills", "invalid skill id"))?;
            if checked.insert(id, entry.id().to_string()).is_some() {
                return Err(invalid("skills", "duplicate skill root"));
            }
        }
        Ok(checked)
    }

    pub(crate) fn assets(
        &self,
        manifest: &ProfileManifest,
        selected: &BTreeMap<String, Vec<u8>>,
    ) -> Result<BTreeMap<String, ProfileAsset>, Failure> {
        let root = self.tree()?;
        let mut assets = BTreeMap::new();
        for (path, rule) in manifest
            .instructions
            .iter()
            .map(|kind| (kind.path(), Some(*kind)))
            .chain(
                manifest
                    .session_start
                    .iter()
                    .map(|kind| (kind.path(), None)),
            )
        {
            let (bytes, executable) = if let Some(bytes) = selected.get(path) {
                (bytes.clone(), false)
            } else {
                self.file(&root, path, BLOB_LIMIT)?
                    .ok_or_else(|| invalid(path, "missing"))?
            };
            match rule {
                Some(kind) => validation::instruction(kind, &bytes),
                None => validation::session_start(&bytes),
            }
            .map_err(|class| invalid(path, class))?;
            assets.insert(path.to_owned(), ProfileAsset::File { bytes, executable });
        }
        for skill in &manifest.skills {
            assets.extend(self.skill(&root, skill.as_str(), SKILL_LIMIT)?);
        }
        Ok(assets)
    }

    pub(crate) fn previous(
        &self,
        path: &str,
        limit: usize,
    ) -> Result<Option<(Vec<u8>, bool)>, Failure> {
        self.file(&self.tree()?, path, limit)
    }

    fn file(
        &self,
        root: &Tree<'_>,
        path: &str,
        limit: usize,
    ) -> Result<Option<(Vec<u8>, bool)>, Failure> {
        let mut tree = root.clone();
        let mut parts = path.split('/').peekable();
        while let Some(name) = parts.next() {
            let Some(entry) = tree.get_name(name) else {
                return Ok(None);
            };
            if parts.peek().is_some() {
                let child = self.subtree(&entry, path)?;
                drop(entry);
                tree = child;
            } else {
                let mode = entry.filemode_raw();
                if !matches!(mode, REGULAR | EXECUTABLE) {
                    return Err(invalid(path, "expected a regular Git blob"));
                }
                if self.size(entry.id(), path)? > limit {
                    return Err(invalid(path, "size"));
                }
                return Ok(Some((self.blob(entry.id(), path)?, mode == EXECUTABLE)));
            }
        }
        Ok(None)
    }

    fn subtree(&self, entry: &TreeEntry<'_>, path: &str) -> Result<Tree<'_>, Failure> {
        if entry.filemode_raw() != DIRECTORY {
            return Err(invalid(path, "expected a Git directory"));
        }
        self.repo
            .find_tree(entry.id())
            .map_err(|_| invalid(path, "unreadable Git directory"))
    }

    fn size(&self, oid: Oid, path: &str) -> Result<usize, Failure> {
        let (size, kind) = self
            .repo
            .odb()
            .and_then(|odb| odb.read_header(oid))
            .map_err(|_| invalid(path, "unreadable Git object"))?;
        if kind != git2::ObjectType::Blob {
            return Err(invalid(path, "expected a Git blob"));
        }
        Ok(size)
    }

    fn blob(&self, oid: Oid, path: &str) -> Result<Vec<u8>, Failure> {
        self.repo
            .find_blob(oid)
            .map(|blob| blob.content().to_vec())
            .map_err(|_| invalid(path, "unreadable Git blob"))
    }

    fn skill(
        &self,
        root: &Tree<'_>,
        id: &str,
        limit: usize,
    ) -> Result<BTreeMap<String, ProfileAsset>, Failure> {
        let prefix = format!("skills/{id}");
        let skills = root
            .get_name("skills")
            .ok_or_else(|| invalid(&prefix, "missing"))?;
        let skills = self.subtree(&skills, &prefix)?;
        let entry = skills
            .get_name(id)
            .ok_or_else(|| invalid(&prefix, "missing"))?;
        let tree = self.subtree(&entry, &prefix)?;

        let mut pending = vec![(String::new(), tree)];
        let mut entries = BTreeMap::new();
        let mut remaining = limit;
        while let Some((base, tree)) = pending.pop() {
            for entry in &tree {
                let name = entry
                    .name()
                    .ok()
                    .filter(|name| safe_entry(name))
                    .ok_or_else(|| invalid(&prefix, "invalid Git entry name"))?;
                let relative = joined(&base, name);
                let path = format!("{prefix}/{relative}");
                let mode = entry.filemode_raw();
                let cost = match mode {
                    DIRECTORY => {
                        pending.push((relative.clone(), self.subtree(&entry, &path)?));
                        MIN_SIZE
                    }
                    REGULAR | EXECUTABLE => self.size(entry.id(), &path)?.max(MIN_SIZE),
                    SYMLINK => {
                        if self.size(entry.id(), &path)? > MIN_SIZE {
                            return Err(invalid(&path, "symlink size"));
                        }
                        MIN_SIZE
                    }
                    _ => return Err(invalid(&path, "unsupported Git mode")),
                };
                remaining = remaining.checked_sub(cost).ok_or_else(|| {
                    failure(
                        "profile.skill_too_large",
                        format!("{prefix}: skill exceeds its tree size limit"),
                    )
                })?;
                if entries.insert(relative, (mode, entry.id())).is_some() {
                    return Err(invalid(&path, "duplicate Git entry"));
                }
            }
        }
        let mut assets = BTreeMap::from([(String::new(), ProfileAsset::Directory)]);
        // Resolve the link graph from modes and link bodies before reading regular files.
        for (relative, &(mode, oid)) in &entries {
            let path = format!("{prefix}/{relative}");
            let asset = match mode {
                DIRECTORY => ProfileAsset::Directory,
                SYMLINK => ProfileAsset::Symlink {
                    target: String::from_utf8(self.blob(oid, &path)?)
                        .ok()
                        .filter(|target| safe_link(target))
                        .ok_or_else(|| invalid(&path, "invalid symlink target"))?,
                },
                _ => ProfileAsset::File {
                    bytes: Vec::new(),
                    executable: mode == EXECUTABLE,
                },
            };
            assets.insert(relative.clone(), asset);
        }
        let links = check_links(&assets, &prefix)?;
        let header = links
            .get("SKILL.md")
            .copied()
            .unwrap_or("SKILL.md")
            .to_owned();
        for (relative, asset) in &mut assets {
            if let ProfileAsset::File { bytes, .. } = asset {
                let path = format!("{prefix}/{relative}");
                let (_, oid) = entries
                    .get(relative)
                    .ok_or_else(|| invalid(&path, "missing Git object"))?;
                *bytes = self.blob(*oid, &path)?;
                if let Ok(text) = std::str::from_utf8(bytes)
                    && !find_secrets(text).is_empty()
                {
                    return Err(invalid(&path, "secret marker"));
                }
            }
        }
        validate_header(&assets, &prefix, &header)?;
        Ok(assets
            .into_iter()
            .map(|(key, value)| (joined(&prefix, &key), value))
            .collect())
    }
}

pub(crate) fn skill_header(
    assets: &BTreeMap<String, ProfileAsset>,
    prefix: &str,
) -> Option<crate::domain::skill::SkillFrontmatter> {
    let path = format!("{prefix}/SKILL.md");
    let asset = match assets.get(&path)? {
        ProfileAsset::Symlink { .. } => {
            let tree = assets
                .iter()
                .filter_map(|(path, asset)| {
                    let relative = path.strip_prefix(prefix)?;
                    let relative = if relative.is_empty() {
                        ""
                    } else {
                        relative.strip_prefix('/')?
                    };
                    let asset = match asset {
                        ProfileAsset::Directory => ProfileAsset::Directory,
                        ProfileAsset::Symlink { target } => ProfileAsset::Symlink {
                            target: target.clone(),
                        },
                        ProfileAsset::File { executable, .. } => ProfileAsset::File {
                            bytes: Vec::new(),
                            executable: *executable,
                        },
                    };
                    Some((relative.to_owned(), asset))
                })
                .collect();
            let resolved = check_links(&tree, prefix).ok()?;
            assets.get(&format!("{prefix}/{}", resolved.get("SKILL.md")?))?
        }
        asset => asset,
    };
    let ProfileAsset::File { bytes, .. } = asset else {
        return None;
    };
    super::skill::parse_frontmatter(std::str::from_utf8(bytes).ok()?)
        .ok()
        .flatten()
}

fn validate_header(
    assets: &BTreeMap<String, ProfileAsset>,
    prefix: &str,
    header: &str,
) -> Result<(), Failure> {
    let bad = || {
        invalid(
            &format!("{prefix}/SKILL.md"),
            "missing or invalid skill header",
        )
    };
    let Some(ProfileAsset::File { bytes, .. }) = assets.get(header) else {
        return Err(bad());
    };
    let text = std::str::from_utf8(bytes).map_err(|_| bad())?;
    let parsed = super::skill::parse_frontmatter(text)
        .ok()
        .flatten()
        .ok_or_else(bad)?;
    if let Some(source) = &parsed.source
        && (super::global::address_problem(source).is_some()
            || !source.sha.as_deref().is_some_and(is_commit))
    {
        return Err(invalid(
            &format!("{prefix}/SKILL.md"),
            "invalid pinned skill pointer",
        ));
    }
    Ok(())
}

fn safe_entry(name: &str) -> bool {
    !name.is_empty()
        && !matches!(name, "." | "..")
        && !name.contains(['/', '\0'])
        && !name.eq_ignore_ascii_case(".git")
}

fn safe_link(target: &str) -> bool {
    !target.is_empty() && !target.starts_with('/') && !target.contains('\0')
}

fn joined(base: &str, name: &str) -> String {
    match (base, name) {
        ("", name) => name.to_owned(),
        (base, "") => base.to_owned(),
        (base, name) => format!("{base}/{name}"),
    }
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(base, _)| base)
}

// Count target components once per link, including cached link lookups.
const LINK_WORK_LIMIT: usize = 1_048_576;

fn resolve<'a>(
    assets: &'a BTreeMap<String, ProfileAsset>,
    link: &'a str,
    target: &'a str,
    links: &mut BTreeMap<&'a str, &'a str>,
    work: &mut usize,
) -> Option<()> {
    struct Frame<'a> {
        link: &'a str,
        path: &'a str,
        parts: std::str::Split<'a, char>,
    }

    let frame = |link, target: &'a str| Frame {
        link,
        path: parent(link),
        parts: target.split('/'),
    };
    let mut stack = vec![frame(link, target)];
    let mut active = BTreeSet::from([link]);
    while let Some(current) = stack.last_mut() {
        let Some(segment) = current.parts.next() else {
            let finished = stack.pop()?;
            active.remove(finished.link);
            if let Some(caller) = stack.last_mut() {
                caller.path = finished.path;
            }
            links.insert(finished.link, finished.path);
            continue;
        };
        *work += 1;
        if *work > LINK_WORK_LIMIT {
            return None;
        }
        if !matches!(assets.get(current.path), Some(ProfileAsset::Directory)) {
            return None;
        }
        match segment {
            "" | "." => (),
            ".." => {
                if current.path.is_empty() {
                    return None;
                }
                current.path = parent(current.path);
            }
            part => {
                let (name, asset) = assets.get_key_value(&joined(current.path, part))?;
                current.path = name;
                if let ProfileAsset::Symlink { target } = asset {
                    if let Some(&dest) = links.get(name.as_str()) {
                        current.path = dest;
                    } else {
                        if !active.insert(name.as_str()) {
                            return None;
                        }
                        stack.push(frame(name, target));
                    }
                }
            }
        }
    }
    Some(())
}

fn check_links<'a>(
    assets: &'a BTreeMap<String, ProfileAsset>,
    prefix: &str,
) -> Result<BTreeMap<&'a str, &'a str>, Failure> {
    let mut links = BTreeMap::new();
    let mut work = 0;
    let mut edges: BTreeMap<&str, Vec<(&str, &str)>> = BTreeMap::new();
    for (path, asset) in assets {
        match asset {
            ProfileAsset::Symlink { target } if !links.contains_key(path.as_str()) => {
                resolve(assets, path, target, &mut links, &mut work).ok_or_else(|| {
                    invalid(
                        &format!("{prefix}/{path}"),
                        if work > LINK_WORK_LIMIT {
                            "symlink resolution exceeds its work limit"
                        } else {
                            "unconfined, missing or cyclic symlink"
                        },
                    )
                })?;
            }
            ProfileAsset::Directory if !path.is_empty() => {
                edges.entry(parent(path)).or_default().push((path, path));
            }
            _ => (),
        }
    }
    for (&path, &target) in &links {
        if matches!(assets.get(target), Some(ProfileAsset::Directory)) {
            edges.entry(parent(path)).or_default().push((target, path));
        }
    }

    // Visit each directory and edge once, detecting back edges on the DFS stack.
    let mut visited = BTreeSet::new();
    let mut active = BTreeSet::from([""]);
    let mut stack = vec![("", edges.get("").into_iter().flatten())];
    while let Some((dir, children)) = stack.last_mut() {
        if let Some(&(target, edge)) = children.next() {
            if active.contains(target) {
                return Err(invalid(
                    &format!("{prefix}/{edge}"),
                    "cyclic directory symlink",
                ));
            }
            if !visited.contains(target) {
                active.insert(target);
                stack.push((target, edges.get(target).into_iter().flatten()));
            }
        } else {
            active.remove(*dir);
            visited.insert(*dir);
            stack.pop();
        }
    }
    Ok(links)
}

#[cfg(test)]
#[path = "../../tests/unit/store/harness_profile.rs"]
mod tests;
