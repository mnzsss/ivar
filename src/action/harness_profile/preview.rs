//! Project what restoring or reverting the profile would change. Nothing here
//! writes a native destination.

use std::collections::{BTreeMap, BTreeSet};

use camino::{Utf8Path, Utf8PathBuf};

use crate::action::Ctx;
use crate::action::session::start::shell_quote;
use crate::domain::harness_profile::settings::{self, Format, Slot};
use crate::domain::harness_profile::{Instructions, SessionStart, block};
use crate::error::{Failure, Outcome, Report, Warning};
use crate::git::linked;
use crate::infra::{git_url, hash};
use crate::store::harness_profile::receipt::{self, Installed, Kind, Provider, Stored};
use crate::store::harness_profile::{ProfileAsset, ProfileRevision, read_revision, state};
use crate::store::layout::GlobalLayout;

use super::{configured_root, home, links_global_instructions};

pub(super) mod report;
mod skills;

pub(crate) use report::{show_preview, show_rollback};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileOperation {
    Apply,
    Rollback,
}

/// A value at a destination. It can hold local secrets: it is never serialized.
#[derive(Debug, Clone, Eq)]
pub enum TargetValue {
    Missing,
    File(Vec<u8>),
    Link(Utf8PathBuf),
}

impl PartialEq for TargetValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Missing, Self::Missing) => true,
            (Self::File(left), Self::File(right)) => left == right,
            (Self::Link(left), Self::Link(right)) => left.as_str() == right.as_str(),
            _ => false,
        }
    }
}

/// One physical change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedTarget {
    pub path: Utf8PathBuf,
    pub before: TargetValue,
    pub after: TargetValue,
    pub executable: bool,
}

/// One value the profile owns, possibly sharing its file with others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedElement {
    pub provider: Provider,
    pub kind: Kind,
    pub skill_id: Option<String>,
    pub path: Utf8PathBuf,
    pub before: TargetValue,
    pub after: TargetValue,
}

#[derive(Debug, Clone)]
pub struct ProfilePlan {
    pub operation: ProfileOperation,
    pub repo_identity: String,
    pub active_receipt_id: Option<String>,
    pub managed_elements: Vec<ManagedElement>,
    pub revision: String,
    /// Empty when the plan cannot be applied.
    pub fingerprint: String,
    pub changes: Vec<PlannedTarget>,
    pub conflicts: Vec<Utf8PathBuf>,
    pub unsupported: Vec<String>,
    /// Instruction files where removing the block puts back the text it
    /// replaced.
    pub restores: BTreeSet<Utf8PathBuf>,
}

/// Whether installing `wanted` over `current` would lose something the profile
/// did not put there. `base` is what was last installed.
fn untracked_conflict(
    base: Option<&TargetValue>,
    current: &TargetValue,
    wanted: &TargetValue,
) -> bool {
    if current == wanted {
        return false;
    }
    match base {
        Some(base) => current != base,
        None => *current != TargetValue::Missing,
    }
}

impl From<&Stored> for TargetValue {
    fn from(value: &Stored) -> Self {
        match value {
            Stored::Missing => Self::Missing,
            Stored::File(bytes) => Self::File(bytes.clone()),
            Stored::Link(target) => Self::Link(target.into()),
        }
    }
}

fn file_value(bytes: Option<Vec<u8>>) -> TargetValue {
    bytes.map_or(TargetValue::Missing, TargetValue::File)
}

/// The logical identity of a managed element.
type Key = (Provider, Kind, Option<String>);

/// The effective native destinations of both harnesses on this machine.
struct Destinations {
    layout: GlobalLayout,
    roots: BTreeMap<Provider, Result<Utf8PathBuf, &'static str>>,
    skills: BTreeMap<Provider, Result<Utf8PathBuf, &'static str>>,
}

/// The real path of a folder that may not exist yet.
fn resolve_folder(dir: &Utf8Path) -> Result<Utf8PathBuf, &'static str> {
    const UNUSABLE: &str = "the harness folder is not a usable directory";
    let mut existing = dir;
    let mut rest = Vec::new();
    loop {
        match std::fs::symlink_metadata(existing) {
            Ok(_) => break,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                rest.push(existing.file_name().ok_or(UNUSABLE)?);
                existing = existing.parent().ok_or(UNUSABLE)?;
            }
            Err(_) => return Err(UNUSABLE),
        }
    }
    let mut real = existing.canonicalize_utf8().map_err(|_| UNUSABLE)?;
    if !real.is_dir() {
        return Err(UNUSABLE);
    }
    real.extend(rest.iter().rev());
    Ok(real)
}

impl Destinations {
    fn new(ctx: &Ctx, home: &Utf8Path) -> Self {
        let mut roots = BTreeMap::new();
        let mut skills = BTreeMap::new();
        let native = |provider| match provider {
            Provider::Claude => crate::domain::provider::Provider::ClaudeCode,
            Provider::Codex => crate::domain::provider::Provider::Codex,
        };
        // A skills folder may be shared with the other harness, as the global
        // skills allow, but may not lead anywhere else. So only a folder that
        // stays inside its own harness folder can be shared.
        let inside = |folder: &Utf8Path| {
            let parent = resolve_folder(folder.parent()?).ok()?;
            resolve_folder(folder)
                .ok()
                .filter(|real| real.starts_with(parent))
        };
        let shared: Vec<_> = Provider::ALL
            .into_iter()
            .filter_map(|provider| inside(&home.join(native(provider).user_skills_dir())))
            .collect();
        for provider in Provider::ALL {
            let (env, default) = match provider {
                Provider::Claude => ("CLAUDE_CONFIG_DIR", ".claude"),
                Provider::Codex => ("CODEX_HOME", ".codex"),
            };
            roots.insert(
                provider,
                resolve_folder(&configured_root(ctx, home, env, default)),
            );
            let folder = home.join(native(provider).user_skills_dir());
            let confined = resolve_folder(&folder).and_then(|real| {
                if inside(&folder).is_some() || shared.contains(&real) {
                    Ok(real)
                } else {
                    Err("the skills folder leads outside its harness folder")
                }
            });
            skills.insert(provider, confined);
        }
        Self {
            layout: GlobalLayout::at(home),
            roots,
            skills,
        }
    }

    fn path(&self, (provider, kind, skill): &Key) -> Result<Utf8PathBuf, &'static str> {
        let file = match (kind, provider) {
            (Kind::Skill, _) => {
                let folder = self
                    .skills
                    .get(provider)
                    .ok_or("unknown harness")?
                    .clone()?;
                let id = skill.as_deref().ok_or("unnamed skill")?;
                crate::domain::name::RepoName::new(id).map_err(|_| "invalid skill id")?;
                return Ok(folder.join(id));
            }
            (Kind::Instructions, Provider::Claude) => "CLAUDE.md",
            (Kind::Instructions, Provider::Codex) => "AGENTS.md",
            (Kind::Model | Kind::SessionStart, Provider::Claude) => "settings.json",
            (Kind::Model, Provider::Codex) => "config.toml",
            (Kind::SessionStart, Provider::Codex) => "hooks.json",
        };
        Ok(self
            .roots
            .get(provider)
            .ok_or("unknown harness")?
            .clone()?
            .join(file))
    }

    fn script(&self, oid: &str, provider: Provider) -> Utf8PathBuf {
        state::snapshots(&self.layout)
            .join(oid)
            .join(script_kind(provider).path())
    }

    fn slot(&self, provider: Provider) -> Slot {
        const OID: char = '\u{1}';
        let path = self.script(&OID.to_string(), provider).into_string();
        let split = |text: &str| {
            let (prefix, suffix) = text.split_once(OID).unwrap_or((text, ""));
            (prefix.to_owned(), suffix.to_owned())
        };
        Slot {
            command: split(&hook_command(Utf8Path::new(&path))),
            script: split(&path),
        }
    }
}

const fn script_kind(provider: Provider) -> SessionStart {
    match provider {
        Provider::Claude => SessionStart::Claude,
        Provider::Codex => SessionStart::Codex,
    }
}

const fn markdown(provider: Provider) -> Instructions {
    match provider {
        Provider::Claude => Instructions::Claude,
        Provider::Codex => Instructions::Codex,
    }
}

fn hook_command(script: &Utf8Path) -> String {
    format!("sh {}", shell_quote(script.as_str()))
}

/// A regular file as it is, following no link.
fn read_target(path: &Utf8Path) -> Result<Option<Vec<u8>>, &'static str> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => std::fs::read(path)
            .map(Some)
            .map_err(|_| "the destination cannot be read"),
        Ok(_) => Err("the destination is a link or not a regular file"),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err("the destination cannot be inspected"),
    }
}

struct Document {
    before: Option<Vec<u8>>,
    after: Option<Vec<u8>>,
    executable: bool,
}

#[derive(Default)]
struct Projection {
    documents: BTreeMap<Utf8PathBuf, Document>,
    links: BTreeMap<Utf8PathBuf, PlannedTarget>,
    elements: Vec<ManagedElement>,
    conflicts: BTreeMap<Utf8PathBuf, &'static str>,
    unsupported: BTreeSet<String>,
}

/// Whether installing the block left nothing of the file's earlier text: the
/// file now holds the block and its line break alone.
fn took_over(provider: Provider, before: &[u8], after: &[u8]) -> bool {
    let Ok(after) = std::str::from_utf8(after) else {
        return false;
    };
    !before.is_empty()
        && matches!(
            block::find(markdown(provider), after),
            Ok(Some(region)) if region.start == 0 && after.get(region.end..) == Some("\n")
        )
}

/// What the first installation of a block added to its file.
#[derive(Default)]
struct FirstInstall {
    /// What it put ahead of the block.
    separator: Option<String>,
    /// The whole text the block took the place of.
    replaced: Option<String>,
    /// Whether it created the file.
    created: bool,
}

impl FirstInstall {
    fn of(provider: Provider, target: &receipt::ReceiptTarget) -> Self {
        let separator = || {
            let Stored::File(after) = &target.file_after else {
                return None;
            };
            let before = match &target.file_before {
                Stored::File(bytes) => bytes.as_slice(),
                _ => &[],
            };
            let after = std::str::from_utf8(after).ok()?;
            let region = block::find(markdown(provider), after).ok()??;
            let added = after.get(..region.start)?.as_bytes().strip_prefix(before)?;
            String::from_utf8(added.to_vec()).ok()
        };
        let replaced = match (&target.file_before, &target.file_after) {
            (Stored::File(before), Stored::File(after)) if took_over(provider, before, after) => {
                String::from_utf8(before.clone()).ok()
            }
            _ => None,
        };
        Self {
            separator: separator(),
            replaced,
            created: target.file_before == Stored::Missing,
        }
    }

    fn added(&self) -> Option<block::Added<'_>> {
        match &self.replaced {
            Some(text) => Some(block::Added::Replacement(text)),
            None => self.separator.as_deref().map(block::Added::Separator),
        }
    }
}

/// What the plan is built from.
struct Request<'a> {
    destinations: Destinations,
    installed: Option<&'a Installed>,
    pointer: Option<&'a receipt::Pointer>,
    /// The revision being installed; absent for a rollback.
    revision: Option<&'a ProfileRevision>,
    wanted: BTreeMap<Key, TargetValue>,
}

impl Request<'_> {
    fn recorded(&self, key: &Key) -> Option<&receipt::ReceiptTarget> {
        self.installed?
            .receipt
            .targets
            .iter()
            .find(|t| t.provider == key.0 && t.kind == key.1 && t.skill_id == key.2)
    }

    fn project(&self) -> Projection {
        let mut projection = Projection::default();
        for (key, wanted) in &self.wanted {
            let path = match self.destinations.path(key) {
                Ok(path) => path,
                Err(reason) => {
                    projection.unsupported.insert(format!(
                        "{} {}: {reason}",
                        key.0.as_str(),
                        key.1.as_str()
                    ));
                    continue;
                }
            };
            let current = if key.1 == Kind::Skill {
                self.skill(&mut projection, key, &path, wanted)
            } else {
                self.value(&mut projection, key, &path, wanted)
            };
            let current = match current {
                Ok(current) => current,
                Err(reason) => {
                    projection.conflicts.entry(path.clone()).or_insert(reason);
                    TargetValue::Missing
                }
            };
            projection.elements.push(ManagedElement {
                provider: key.0,
                kind: key.1,
                skill_id: key.2.clone(),
                path,
                before: current,
                after: wanted.clone(),
            });
        }
        if self.revision.is_none() {
            self.restore_images(&mut projection);
        }
        projection
    }

    /// Put back the exact previous file when nothing else changed it since.
    fn restore_images(&self, projection: &mut Projection) {
        let targets = self.installed.into_iter().flat_map(|i| &i.receipt.targets);
        for target in targets {
            if projection.conflicts.contains_key(&target.path) {
                continue;
            }
            if let Some(document) = projection.documents.get_mut(&target.path)
                && file_value(document.before.clone()) == TargetValue::from(&target.file_after)
            {
                document.after = match &target.file_before {
                    Stored::File(bytes) => Some(bytes.clone()),
                    _ => None,
                };
            }
        }
    }

    /// A value inside a shared document.
    fn value(
        &self,
        projection: &mut Projection,
        key: &Key,
        path: &Utf8Path,
        wanted: &TargetValue,
    ) -> Result<TargetValue, &'static str> {
        let (provider, kind, _) = key;
        if *kind == Kind::Instructions
            && *provider == Provider::Codex
            && path
                .parent()
                .is_some_and(|root| root.join("AGENTS.override.md").exists())
        {
            return Err("AGENTS.override.md hides the instruction destination");
        }
        if *kind == Kind::Instructions && links_global_instructions(&self.destinations.layout, path)
        {
            return Err(
                "it is ivar's link to the global instructions. Delete or rename `~/.ivar/global/repo/instructions/AGENTS.md`, or leave this agent out with `ivar init -g --provider <id>`, then run `ivar skill sync -g`",
            );
        }
        let existing = match projection.documents.get(path) {
            Some(document) => document.after.clone(),
            None => {
                let before = read_target(path)?;
                projection.documents.insert(
                    path.to_owned(),
                    Document {
                        before: before.clone(),
                        after: before.clone(),
                        executable: false,
                    },
                );
                before
            }
        };
        let existing = existing.as_deref();
        let format = match provider {
            Provider::Claude => Format::Json,
            Provider::Codex => Format::Toml,
        };
        let slot = self.destinations.slot(*provider);
        let text = || {
            std::str::from_utf8(existing.unwrap_or_default())
                .map_err(|_| "the instruction file is not UTF-8")
        };
        let current = match kind {
            Kind::Instructions => {
                let text = text()?;
                file_value(
                    block::find(markdown(*provider), text)?
                        .and_then(|region| text.get(region))
                        .map(|block| block.as_bytes().to_vec()),
                )
            }
            Kind::Model => file_value(settings::model(format, existing)?.map(String::into_bytes)),
            _ => {
                if *provider == Provider::Codex {
                    let config = self
                        .destinations
                        .path(&(Provider::Codex, Kind::Model, None))?;
                    settings::inline_hook_collides(read_target(&config)?.as_deref(), &slot)?;
                }
                file_value(settings::hook(existing, &slot)?)
            }
        };
        let base = self.recorded(key).map(|t| TargetValue::from(&t.after));
        if untracked_conflict(base.as_ref(), &current, wanted) {
            return Err(if base.is_some() {
                "the installed value was changed outside the profile"
            } else {
                "an existing value was not installed by the profile"
            });
        }
        if current == *wanted {
            return Ok(current);
        }
        let bytes = match wanted {
            TargetValue::File(bytes) => Some(bytes.as_slice()),
            _ => None,
        };
        let after = match kind {
            Kind::Instructions => self.placed_block(key, path, text()?, bytes)?,
            Kind::Model => {
                let model = bytes
                    .map(std::str::from_utf8)
                    .transpose()
                    .map_err(|_| "the model is not UTF-8")?;
                Some(settings::set_model(format, existing, model)?)
            }
            _ => Some(settings::set_hook(existing, &slot, bytes)?),
        };
        if let Some(document) = projection.documents.get_mut(path) {
            document.after = after;
            document.executable |= *kind == Kind::SessionStart && bytes.is_some();
        }
        Ok(current)
    }

    /// The instruction file with the block replaced by `bytes`; `None` when
    /// the file goes away.
    fn placed_block(
        &self,
        key: &Key,
        path: &Utf8Path,
        text: &str,
        bytes: Option<&[u8]>,
    ) -> Result<Option<Vec<u8>>, &'static str> {
        let block = bytes
            .map(std::str::from_utf8)
            .transpose()
            .map_err(|_| "the profile block is not UTF-8")?;
        // Only an apply writes a receipt that keeps the text it replaces.
        if let Some(block) = block
            && self.revision.is_some()
            && block::repeats(text, block)
        {
            return Ok(Some(format!("{block}\n").into_bytes()));
        }
        let first = match block {
            Some(_) => FirstInstall::default(),
            None => self.first_install(key, path)?,
        };
        let after = block::place(markdown(key.0), text, block, first.added())?;
        // A file the profile created goes away with its block.
        Ok((!(after.is_empty() && block.is_none() && first.created)).then(|| after.into_bytes()))
    }

    /// What the installation that first added the block did to its file. Later
    /// activations only replace the block, so their receipts no longer say.
    fn first_install(&self, key: &Key, path: &Utf8Path) -> Result<FirstInstall, &'static str> {
        const HISTORY: &str = "the profile history cannot be verified";
        let Some(installed) = self.installed else {
            return Ok(FirstInstall::default());
        };
        let current = &installed.receipt;
        let mut seen = BTreeSet::from([current.receipt_id.clone()]);
        let mut earlier: Option<receipt::Receipt> = None;
        loop {
            let receipt = earlier.as_ref().unwrap_or(current);
            let Some(target) = receipt.targets.iter().find(|t| {
                t.provider == key.0 && t.kind == key.1 && t.skill_id == key.2 && t.path == path
            }) else {
                return Ok(FirstInstall::default());
            };
            if target.before == Stored::Missing {
                return Ok(FirstInstall::of(key.0, target));
            }
            let Some(prior) = &receipt.prior_receipt_id else {
                return Ok(FirstInstall::default());
            };
            if !seen.insert(prior.clone()) {
                return Err(HISTORY);
            }
            let prior =
                receipt::read_receipt(&self.destinations.layout, prior).map_err(|_| HISTORY)?;
            if prior.repo_identity != current.repo_identity {
                return Err(HISTORY);
            }
            earlier = Some(prior);
        }
    }

    fn skill(
        &self,
        projection: &mut Projection,
        key: &Key,
        path: &Utf8Path,
        wanted: &TargetValue,
    ) -> Result<TargetValue, &'static str> {
        let current = skills::read(path)?;
        let id = key.2.as_deref().ok_or("unnamed skill")?;
        let base = self.recorded(key).map(|t| TargetValue::from(&t.after));
        let adoptable = base.is_none()
            && matches!(wanted, TargetValue::Link(_))
            && match (&current, self.revision) {
                (TargetValue::Link(target), Some(revision)) => {
                    skills::installed_by_ivar(&self.destinations.layout, revision, id, target)
                }
                _ => false,
            };
        if !adoptable && untracked_conflict(base.as_ref(), &current, wanted) {
            return Err("the skill entry was not installed by the profile or was changed");
        }
        if current != *wanted {
            // A skill needs no executable file to run commands: `SKILL.md` can
            // hold hooks and commands, and any script can be given to a shell.
            let executable = matches!(wanted, TargetValue::Link(_));
            projection.links.insert(
                path.to_owned(),
                PlannedTarget {
                    path: path.to_owned(),
                    before: current.clone(),
                    after: wanted.clone(),
                    executable,
                },
            );
        }
        Ok(current)
    }
}

/// What a revision asks of each harness, plus removal of what it no longer
/// selects.
fn wanted_by(
    revision: &ProfileRevision,
    destinations: &Destinations,
    installed: Option<&Installed>,
    conflicts: &mut BTreeMap<Utf8PathBuf, &'static str>,
) -> BTreeMap<Key, TargetValue> {
    let manifest = &revision.manifest;
    let mut wanted = BTreeMap::new();
    for provider in Provider::ALL {
        let kind = markdown(provider);
        let fragments: Vec<_> = [Instructions::Common, kind]
            .into_iter()
            .filter(|fragment| manifest.instructions.contains(fragment))
            .filter_map(|fragment| match revision.assets.get(fragment.path()) {
                Some(ProfileAsset::File { bytes, .. }) => std::str::from_utf8(bytes).ok(),
                _ => None,
            })
            .collect();
        if !fragments.is_empty() {
            let key = (provider, Kind::Instructions, None);
            match block::compose(kind, &fragments) {
                Ok(block) => {
                    wanted.insert(key, TargetValue::File(block.into_bytes()));
                }
                Err(reason) => {
                    if let Ok(path) = destinations.path(&key) {
                        conflicts.insert(path, reason);
                    }
                }
            }
        }
        let settings = match provider {
            Provider::Claude => &manifest.settings.claude,
            Provider::Codex => &manifest.settings.codex,
        };
        if let Some(model) = settings.as_ref().and_then(|s| s.model.as_deref()) {
            wanted.insert(
                (provider, Kind::Model, None),
                TargetValue::File(model.as_bytes().to_vec()),
            );
        }
        if manifest.session_start.contains(&script_kind(provider)) {
            let handler = serde_json::json!({
                "type": "command",
                "command": hook_command(&destinations.script(&revision.oid, provider)),
            });
            let group = match provider {
                Provider::Claude => serde_json::json!({"matcher": "", "hooks": [handler]}),
                Provider::Codex => serde_json::json!({"hooks": [handler]}),
            };
            wanted.insert(
                (provider, Kind::SessionStart, None),
                TargetValue::File(group.to_string().into_bytes()),
            );
        }
        for skill in &manifest.skills {
            let snapshot = state::snapshots(&destinations.layout)
                .join(&revision.oid)
                .join("skills")
                .join(skill.as_str());
            wanted.insert(
                (provider, Kind::Skill, Some(skill.as_str().to_owned())),
                TargetValue::Link(snapshot),
            );
        }
    }
    for target in installed.into_iter().flat_map(|i| &i.receipt.targets) {
        if target.after != Stored::Missing {
            wanted
                .entry((target.provider, target.kind, target.skill_id.clone()))
                .or_insert(TargetValue::Missing);
        }
    }
    wanted
}

/// The identity of the linked repository, without its address or credentials.
pub(super) fn repo_identity(repo: &Utf8Path) -> Result<String, Failure> {
    let unavailable = || {
        Failure::blocked(
            "profile.origin_unavailable",
            "the linked global repository needs exactly one local remote.origin.url",
        )
    };
    if !linked::is_repository(repo).map_err(|_| unavailable())? {
        return Err(Failure::blocked(
            "profile.unlinked",
            "no linked global repository; set one up with ivar init -g",
        ));
    }
    let urls = linked::origin_urls(repo).map_err(|_| unavailable())?;
    let [url] = urls.as_slice() else {
        return Err(unavailable());
    };
    if url.is_empty() {
        return Err(unavailable());
    }
    Ok(format!(
        "origin-sha256:{}",
        hash::text(&git_url::drop_credentials(url))
    ))
}

/// The active installation, refused unless it belongs to this repository and
/// these destinations.
fn installed(
    destinations: &Destinations,
    identity: &str,
    pointer: Option<&receipt::Pointer>,
) -> Result<Option<Installed>, Failure> {
    let Some(pointer) = pointer else {
        return Ok(None);
    };
    let Some(installed) = receipt::installed(&destinations.layout, pointer)? else {
        return Ok(None);
    };
    if installed.receipt.repo_identity != identity {
        return Err(Failure::blocked(
            "profile.repo_mismatch",
            "the active profile came from another remote of the global repository",
        ));
    }
    for target in &installed.receipt.targets {
        let key = (target.provider, target.kind, target.skill_id.clone());
        if !destinations
            .path(&key)
            .is_ok_and(|path| path.as_str() == target.path.as_str())
        {
            return Err(Failure::blocked(
                "profile.state_conflict",
                "the active profile was installed in other harness folders",
            ));
        }
    }
    Ok(Some(installed))
}

/// The one encoding of everything a preview showed. It binds hashes, never the
/// values themselves.
fn fingerprint(
    plan: &ProfilePlan,
    destinations: &Destinations,
    documents: &BTreeMap<Utf8PathBuf, Document>,
    pointer: Option<&receipt::Pointer>,
    scripts: &[String],
) -> Result<String, Failure> {
    let encode = |value: &TargetValue| match value {
        TargetValue::Missing => ("missing", String::new()),
        TargetValue::File(bytes) => ("file", hash::bytes(bytes)),
        TargetValue::Link(target) => ("link", target.to_string()),
    };
    let elements: Vec<_> = plan
        .managed_elements
        .iter()
        .map(|e| {
            (
                &e.provider,
                &e.kind,
                &e.skill_id,
                &e.path,
                encode(&e.before),
                encode(&e.after),
            )
        })
        .collect();
    let documents: Vec<_> = documents
        .iter()
        .map(|(path, document)| {
            (
                path,
                encode(&file_value(document.before.clone())),
                encode(&file_value(document.after.clone())),
            )
        })
        .collect();
    let changes: Vec<_> = plan
        .changes
        .iter()
        .map(|c| (&c.path, encode(&c.before), encode(&c.after), c.executable))
        .collect();
    let roots: Vec<_> = destinations
        .roots
        .values()
        .chain(destinations.skills.values())
        .map(|root| root.as_ref().ok())
        .collect();
    let evidence = serde_json::to_vec(&(
        1_u32,
        plan.operation == ProfileOperation::Apply,
        (&plan.repo_identity, &plan.revision),
        pointer,
        roots,
        elements,
        documents,
        changes,
        scripts,
    ))
    .map_err(|_| Failure::failed("profile.fingerprint", "cannot encode the preview"))?;
    Ok(hash::bytes(&evidence))
}

/// Turn a projection into the plan and its diagnostics.
fn finish(
    request: &Request<'_>,
    mut projection: Projection,
    operation: ProfileOperation,
    repo_identity: String,
    revision: String,
) -> Outcome<ProfilePlan> {
    let mut changes: Vec<_> = projection.links.values().cloned().collect();
    for (path, document) in &projection.documents {
        if document.before != document.after && !projection.conflicts.contains_key(path) {
            changes.push(PlannedTarget {
                path: path.clone(),
                before: file_value(document.before.clone()),
                after: file_value(document.after.clone()),
                executable: document.executable,
            });
        }
    }
    changes.sort_by(|a, b| a.path.cmp(&b.path));
    projection.elements.sort_by(|a, b| {
        (&a.path, &a.provider, &a.kind, &a.skill_id).cmp(&(
            &b.path,
            &b.provider,
            &b.kind,
            &b.skill_id,
        ))
    });

    let restores = projection
        .elements
        .iter()
        .filter(|element| {
            element.kind == Kind::Instructions
                && element.before != TargetValue::Missing
                && element.after == TargetValue::Missing
        })
        .filter(|element| {
            let key = (element.provider, element.kind, None);
            request
                .first_install(&key, &element.path)
                .is_ok_and(|first| first.replaced.is_some())
        })
        .map(|element| element.path.clone())
        .collect();

    let layout = &request.destinations.layout;
    let mut warnings: Vec<_> = projection
        .conflicts
        .iter()
        .map(|(path, reason)| Warning::new("profile.conflict", path.as_str(), *reason))
        .chain(projection.unsupported.iter().map(|reason| {
            Warning::new(
                "profile.unsupported",
                layout.root().as_str(),
                reason.clone(),
            )
        }))
        .collect();
    if state::journal_pending(layout) {
        warnings.push(Warning::new(
            "profile.recovery_pending",
            layout.root().as_str(),
            "profile recovery is pending; run ivar profile recover",
        ));
    }

    let mut plan = ProfilePlan {
        operation,
        repo_identity,
        active_receipt_id: request.installed.map(|i| i.receipt.receipt_id.clone()),
        managed_elements: projection.elements,
        revision,
        fingerprint: String::new(),
        changes,
        conflicts: projection.conflicts.into_keys().collect(),
        unsupported: projection.unsupported.into_iter().collect(),
        restores,
    };
    if warnings.is_empty() {
        let scripts: Vec<_> = request
            .revision
            .into_iter()
            .flat_map(|r| {
                r.manifest
                    .session_start
                    .iter()
                    .filter_map(|kind| match r.assets.get(kind.path()) {
                        Some(ProfileAsset::File { bytes, .. }) => Some(hash::bytes(bytes)),
                        _ => None,
                    })
            })
            .collect();
        plan.fingerprint = fingerprint(
            &plan,
            &request.destinations,
            &projection.documents,
            request.pointer,
            &scripts,
        )?;
    }
    Ok(Report::with_warnings(plan, warnings))
}

/// Plan the restoration of a pinned local revision. Writes nothing.
///
/// # Errors
///
/// Refuses an invalid revision, an unidentifiable repository or unusable local
/// state. Conflicts at destinations are part of the plan, not errors.
pub fn preview_revision(ctx: &Ctx, rev: &str) -> Outcome<ProfilePlan> {
    let home = home(ctx)?;
    let destinations = Destinations::new(ctx, &home);
    let repo = destinations.layout.repo();
    let identity = repo_identity(&repo)?;
    let revision = read_revision(&repo, rev)?;
    let pointer = receipt::read_active(&destinations.layout)?;
    let installed = installed(&destinations, &identity, pointer.as_ref())?;
    let mut refused = BTreeMap::new();
    let wanted = wanted_by(&revision, &destinations, installed.as_ref(), &mut refused);
    let request = Request {
        destinations,
        installed: installed.as_ref(),
        pointer: pointer.as_ref(),
        revision: Some(&revision),
        wanted,
    };
    let mut projection = request.project();
    projection.conflicts.extend(refused);
    finish(
        &request,
        projection,
        ProfileOperation::Apply,
        identity,
        revision.oid.clone(),
    )
}

/// Plan the reversal of the last activation. Writes nothing. The plan's
/// revision is the one being reverted.
///
/// # Errors
///
/// Refuses when nothing is active or the local state cannot be verified.
pub(crate) fn preview_rollback(ctx: &Ctx) -> Outcome<ProfilePlan> {
    let home = home(ctx)?;
    let destinations = Destinations::new(ctx, &home);
    let no_active = || {
        Failure::blocked(
            "profile.no_active_receipt",
            "no activated profile to roll back",
        )
    };
    let pointer = receipt::read_active(&destinations.layout)?
        .filter(|pointer| pointer.active.is_some())
        .ok_or_else(no_active)?;
    let identity = repo_identity(&destinations.layout.repo())?;
    let installed = installed(&destinations, &identity, Some(&pointer))?.ok_or_else(no_active)?;
    if let Some(prior) = &installed.receipt.prior_receipt_id
        && receipt::read_receipt(&destinations.layout, prior)?.repo_identity != identity
    {
        return Err(Failure::blocked(
            "profile.repo_mismatch",
            "the previous profile came from another remote of the global repository",
        ));
    }
    let wanted = installed
        .receipt
        .targets
        .iter()
        .map(|t| {
            (
                (t.provider, t.kind, t.skill_id.clone()),
                TargetValue::from(&t.before),
            )
        })
        .collect();
    let request = Request {
        destinations,
        installed: Some(&installed),
        pointer: Some(&pointer),
        revision: None,
        wanted,
    };
    let projection = request.project();
    finish(
        &request,
        projection,
        ProfileOperation::Rollback,
        identity,
        installed.receipt.oid.clone(),
    )
}

#[cfg(test)]
#[path = "../../../tests/unit/action/harness_profile/preview.rs"]
mod tests;

pub(super) fn validate_receipt(ctx: &Ctx, receipt: &receipt::Receipt) -> Result<(), Failure> {
    let destinations = Destinations::new(ctx, &home(ctx)?);
    for target in &receipt.targets {
        let key = (target.provider, target.kind, target.skill_id.clone());
        if !destinations
            .path(&key)
            .is_ok_and(|path| path.as_str() == target.path.as_str())
        {
            return Err(receipt::conflict(
                "the receipt names other harness destinations",
            ));
        }
    }
    Ok(())
}
