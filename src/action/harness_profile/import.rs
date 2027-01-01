//! Preview and commit selected portable assets in the editable global clone.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};

use camino::{Utf8Path, Utf8PathBuf};
use serde::Serialize;

use crate::action::Ctx;
use crate::domain::harness_profile::{
    BLOB_LIMIT, Instructions, MANIFEST_PATH, ProfileManifest, SessionStart, block, parse_manifest,
};
use crate::domain::sanitize::{SanitizeContext, redact_text};
use crate::error::{Failure, FixAction, Outcome, Report, Warning, WriteHuman};
use crate::infra::hash;
use crate::store::harness_profile::state::{journal_exists, journal_path, journal_pending};
use crate::store::harness_profile::{Pinned, invalid};
use crate::store::layout::GlobalLayout;

use super::{configured_root, home, links_global_instructions};

mod git_edit;
use git_edit::{checked_branch, commit, unlinked};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Include {
    Instructions,
    Skills,
    Models,
    SessionStart,
}

#[derive(Debug)]
pub(crate) struct Input {
    pub include: Vec<Include>,
    pub session_start_scripts: Vec<String>,
    pub expect: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Preview {
    head: String,
    branch: String,
    include: BTreeSet<Include>,
    manifest: ProfileManifest,
    origins: BTreeMap<String, Utf8PathBuf>,
    diff: Vec<Change>,
    fingerprint: String,
    commit: Option<String>,
}

#[derive(Debug, Serialize)]
struct Change {
    path: String,
    before: Option<Content>,
    after: Option<Content>,
}

#[derive(Debug, Serialize)]
struct Content {
    size: usize,
    sha256: String,
    executable: bool,
    sanitized: Option<String>,
}

impl WriteHuman for Preview {
    fn write_human(&self, writer: &mut impl Write) -> io::Result<()> {
        writeln!(writer, "Profile at {} ({})", self.head, self.branch)?;
        writeln!(writer, "Selection {:?}", self.include)?;
        writeln!(
            writer,
            "Skills {}",
            serde_json::to_string(&self.manifest.skills)?
        )?;
        for (key, path) in &self.origins {
            writeln!(writer, "{key} from {:?}", path.as_str())?;
        }
        for change in &self.diff {
            writeln!(writer, "{}", change.path)?;
            if let Some(before) = &change.before {
                before.write_diff(writer, '-')?;
            }
            if let Some(after) = &change.after {
                after.write_diff(writer, '+')?;
            }
        }
        if let Some(commit) = &self.commit {
            writeln!(writer, "Commit {commit}")?;
        }
        writeln!(writer, "Fingerprint {}", self.fingerprint)
    }
}

impl Content {
    fn write_diff(&self, writer: &mut impl Write, marker: char) -> io::Result<()> {
        writeln!(
            writer,
            "{marker} {} bytes, SHA-256 {}",
            self.size, self.sha256
        )?;
        if let Some(text) = &self.sanitized {
            for line in text.lines() {
                writeln!(writer, "{marker} {}", line.escape_debug())?;
            }
        }
        Ok(())
    }
}

fn blocked(code: &'static str, what: &str) -> Failure {
    Failure::blocked(code, what)
}

pub(in crate::action) fn recovery() -> Failure {
    blocked("profile.recovery_pending", "profile recovery is pending").fix(
        FixAction::safe(
            "profile.recover",
            "Recover the local profile before modifying it.",
        )
        .command("ivar profile recover"),
    )
}

#[derive(Debug, Serialize)]
pub(crate) struct Recovery {
    commit: Option<String>,
    activation: Option<super::apply::ActivationRecovery>,
}

impl WriteHuman for Recovery {
    fn write_human(&self, writer: &mut impl Write) -> io::Result<()> {
        if let Some(activation) = &self.activation {
            return match activation {
                super::apply::ActivationRecovery::Committed => {
                    writeln!(writer, "Cleaned up a committed profile transaction")
                }
                super::apply::ActivationRecovery::Reverted => {
                    writeln!(writer, "Reverted an interrupted profile transaction")
                }
            };
        }
        match &self.commit {
            Some(commit) => writeln!(writer, "Recovered profile import {commit}"),
            None => writeln!(writer, "No profile import is pending recovery"),
        }
    }
}

pub(crate) fn recover(ctx: &Ctx) -> Outcome<Recovery> {
    let layout = GlobalLayout::at(&home(ctx)?);
    let empty = Recovery {
        commit: None,
        activation: None,
    };
    if !layout.root().exists() {
        return Ok(Report::new(empty));
    }
    let _lock = crate::infra::fs::lock_exclusive(&layout.lock())?;
    if !journal_exists(&layout)? {
        return Ok(Report::new(empty));
    }
    let path = journal_path(&layout);
    let invalid = || {
        blocked(
            "profile.invalid_journal",
            "invalid profile recovery journal",
        )
    };
    #[derive(serde::Deserialize)]
    struct JournalHeader {
        #[serde(default, deserialize_with = "present_schema")]
        schema: Option<u32>,
    }

    fn present_schema<'de, D: serde::Deserializer<'de>>(
        decoder: D,
    ) -> Result<Option<u32>, D::Error> {
        serde::Deserialize::deserialize(decoder).map(Some)
    }

    let handle = File::open(&path).map_err(|_| invalid())?;
    let header: JournalHeader =
        serde_json::from_reader(io::BufReader::new(handle)).map_err(|_| invalid())?;
    let recovered = match header.schema {
        None => Recovery {
            commit: Some(git_edit::recover(&layout.repo(), &path)?),
            ..empty
        },
        Some(1) => Recovery {
            activation: Some(super::apply::recover_activation(
                ctx,
                &layout,
                &fs::read(&path).map_err(|_| invalid())?,
            )?),
            ..empty
        },
        Some(_) => return Err(invalid()),
    };
    Ok(Report::new(recovered))
}

pub(crate) fn run(ctx: &Ctx, input: &Input) -> Outcome<Preview> {
    let selection = Selection::new(input)?;
    let home = home(ctx)?;
    let layout = GlobalLayout::at(&home);
    let repo = layout.repo();
    let _lock = if input.expect.is_some() {
        if !repo.is_dir() {
            return Err(unlinked());
        }
        let lock = crate::infra::fs::lock_exclusive(&layout.lock())?;
        if journal_exists(&layout)? {
            return Err(recovery());
        }
        Some(lock)
    } else {
        None
    };

    let (mut preview, edits) = prepare(ctx, &home, &repo, &selection)?;
    if let Some(expect) = &input.expect {
        if expect != &preview.fingerprint {
            return Err(blocked(
                "profile.stale_preview",
                "profile import changed; preview the selection again",
            ));
        }
        if !edits.is_empty() {
            preview.commit = Some(commit(&repo, &journal_path(&layout), &preview, &edits)?);
        }
    }

    let mut report = Report::new(preview);
    if input.expect.is_none() && journal_pending(&layout) {
        report.warn(
            Warning::new(
                "profile.recovery_pending",
                layout.root().as_str(),
                "profile recovery is pending; run ivar profile recover",
            )
            .advisory(),
        );
    }
    Ok(report)
}

struct Selection<'a> {
    include: BTreeSet<Include>,
    scripts: BTreeMap<SessionStart, &'a Utf8Path>,
}

impl<'a> Selection<'a> {
    fn new(input: &'a Input) -> Result<Self, Failure> {
        let include: BTreeSet<_> = input.include.iter().copied().collect();
        let wants_scripts = include.contains(&Include::SessionStart);
        let mut scripts = BTreeMap::new();
        for association in &input.session_start_scripts {
            let (provider, path) = association.split_once('=').ok_or_else(selection_error)?;
            let kind = match provider {
                "claude-code" => SessionStart::Claude,
                "codex" => SessionStart::Codex,
                _ => return Err(selection_error()),
            };
            if path.is_empty() || scripts.insert(kind, Utf8Path::new(path)).is_some() {
                return Err(selection_error());
            }
        }
        if wants_scripts == scripts.is_empty() {
            return Err(selection_error());
        }
        Ok(Self { include, scripts })
    }
}

fn selection_error() -> Failure {
    blocked(
        "profile.session_start_selection",
        "SessionStart requires --include session-start and one --session-start-script provider=path per selected provider (claude-code or codex)",
    )
}

struct Sources {
    origins: BTreeMap<String, Utf8PathBuf>,
    blobs: BTreeMap<String, Vec<u8>>,
}

impl Sources {
    fn read(
        &mut self,
        root: &Utf8Path,
        file: &Utf8Path,
        label: &str,
        limit: Option<usize>,
    ) -> Result<Option<Vec<u8>>, Failure> {
        let unreadable = || invalid(label, "unreadable local file");
        let meta = match fs::symlink_metadata(file) {
            Ok(meta) => meta,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(unreadable()),
        };
        if !meta.is_file() {
            return Err(invalid(label, "expected a regular local file"));
        }
        let root = root.canonicalize_utf8().map_err(|_| unreadable())?;
        let canonical = file.canonicalize_utf8().map_err(|_| unreadable())?;
        if !canonical.starts_with(&root) {
            return Err(invalid(label, "source outside provider root"));
        }
        let relative = canonical.strip_prefix(&root).map_err(|_| unreadable())?;
        let mut handle = open_regular(&root, relative).map_err(|_| unreadable())?;
        if !handle.metadata().map_err(|_| unreadable())?.is_file() {
            return Err(invalid(label, "expected a regular local file"));
        }
        let mut bytes = Vec::new();
        if let Some(limit) = limit {
            handle
                .take(limit as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| unreadable())?;
            if bytes.len() > limit {
                return Err(invalid(label, "size"));
            }
        } else {
            handle.read_to_end(&mut bytes).map_err(|_| unreadable())?;
        }
        self.origins.insert(label.to_owned(), canonical);
        Ok(Some(bytes))
    }
}

#[cfg(unix)]
fn open_regular(root: &Utf8Path, relative: &Utf8Path) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, open, openat};

    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let mut dir = open(root.as_std_path(), flags | OFlags::DIRECTORY, Mode::empty())?;
    let mut parts = relative.iter().peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return Ok(File::from(openat(&dir, part, flags, Mode::empty())?));
        }
        dir = openat(&dir, part, flags | OFlags::DIRECTORY, Mode::empty())?;
    }
    Err(io::Error::from(io::ErrorKind::InvalidInput))
}

#[cfg(not(unix))]
fn open_regular(root: &Utf8Path, relative: &Utf8Path) -> io::Result<File> {
    File::open(root.join(relative))
}

/// Exporting the installed block would version it inside itself.
fn installed_block(file: &Utf8Path) -> Failure {
    blocked(
        "profile.instructions_installed",
        &format!("{file:?} holds the instructions an activated profile installed"),
    )
    .fix(
        FixAction::safe(
            "profile.rollback",
            "Roll back the active profile, which keeps your own text, then import and apply again.",
        )
        .command("ivar profile rollback"),
    )
    .fix(FixAction::safe(
        "profile.remove_block",
        "With no active profile, delete the block between the `ivar:profile` markers.",
    ))
}

/// ivar's own link holds the global instructions, which are not a file of
/// this machine to export.
fn linked_instructions(file: &Utf8Path) -> Failure {
    blocked(
        "profile.instructions_linked",
        &format!("{file:?} is ivar's link to the global instructions"),
    )
    .fix(FixAction::safe(
        "profile.remove_source",
        "Delete or rename `~/.ivar/global/repo/instructions/AGENTS.md`, run `ivar skill sync -g`, write the file of each agent, then import again.",
    ))
    .fix(FixAction::safe(
        "profile.leave_agent_out",
        "Leave the agent out with `ivar init -g --provider <id>`, naming every agent you keep, then write its file and import again.",
    ))
}

fn instructions(
    layout: &GlobalLayout,
    claude: &Utf8Path,
    codex: &Utf8Path,
    manifest: &mut ProfileManifest,
    sources: &mut Sources,
) -> Result<(), Failure> {
    let claude_file = claude.join("CLAUDE.md");
    let codex_file = codex.join("AGENTS.md");
    for file in [&claude_file, &codex_file] {
        if links_global_instructions(layout, file) {
            return Err(linked_instructions(file));
        }
    }
    let c = sources.read(
        claude,
        &claude_file,
        Instructions::Claude.path(),
        Some(BLOB_LIMIT),
    )?;
    let x = sources.read(
        codex,
        &codex_file,
        Instructions::Codex.path(),
        Some(BLOB_LIMIT),
    )?;
    for (file, bytes) in [(&claude_file, &c), (&codex_file, &x)] {
        if bytes.as_deref().is_some_and(block::holds_marker) {
            return Err(installed_block(file));
        }
    }
    manifest.instructions.clear();
    if c.is_some() && c == x {
        manifest.instructions.push(Instructions::Common);
        sources.blobs.insert(
            Instructions::Common.path().to_owned(),
            c.unwrap_or_default(),
        );
    } else {
        for (kind, bytes) in [(Instructions::Claude, c), (Instructions::Codex, x)] {
            if let Some(bytes) = bytes {
                manifest.instructions.push(kind);
                sources.blobs.insert(kind.path().to_owned(), bytes);
            }
        }
    }
    Ok(())
}

fn models(
    claude: &Utf8Path,
    codex: &Utf8Path,
    manifest: &mut ProfileManifest,
    sources: &mut Sources,
) -> Result<(), Failure> {
    use crate::domain::harness_profile::ProviderSettings;
    let claude_path = "settings.claude.model";
    let codex_path = "settings.codex.model";
    let c = sources.read(claude, &claude.join("settings.json"), claude_path, None)?;
    let x = sources.read(codex, &codex.join("config.toml"), codex_path, None)?;
    manifest.settings.claude = if let Some(bytes) = c {
        let bad = || invalid(claude_path, "invalid model or JSON format");
        let document: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(&bytes).map_err(|_| bad())?;
        document
            .get("model")
            .map(|value| {
                value
                    .as_str()
                    .map(|model| ProviderSettings {
                        model: Some(model.to_owned()),
                    })
                    .ok_or_else(bad)
            })
            .transpose()?
    } else {
        None
    };
    manifest.settings.codex = if let Some(bytes) = x {
        let bad = || invalid(codex_path, "invalid model or TOML format");
        let document = std::str::from_utf8(&bytes)
            .map_err(|_| bad())?
            .parse::<toml_edit::DocumentMut>()
            .map_err(|_| bad())?;
        document
            .get("model")
            .map(|value| {
                value
                    .as_str()
                    .map(|model| ProviderSettings {
                        model: Some(model.to_owned()),
                    })
                    .ok_or_else(bad)
            })
            .transpose()?
    } else {
        None
    };
    Ok(())
}

fn gather(
    ctx: &Ctx,
    home: &Utf8Path,
    pinned: &Pinned,
    selection: &Selection<'_>,
    manifest: &mut ProfileManifest,
) -> Result<Sources, Failure> {
    let mut sources = Sources {
        origins: BTreeMap::new(),
        blobs: BTreeMap::new(),
    };
    let claude = configured_root(ctx, home, "CLAUDE_CONFIG_DIR", ".claude");
    let codex = configured_root(ctx, home, "CODEX_HOME", ".codex");
    if selection.include.contains(&Include::Instructions) {
        let layout = GlobalLayout::at(home);
        instructions(&layout, &claude, &codex, manifest, &mut sources)?;
    }
    if selection.include.contains(&Include::Skills) {
        let repo = GlobalLayout::at(home).repo();
        let strict = pinned.skill_folders()?;
        let folders = crate::action::global::pinned_skill_folders(&repo, &pinned.oid.to_string())
            .map_err(|_| invalid("skills", "unreadable Git tree"))?;
        if folders.len() != strict.len()
            || strict
                .iter()
                .any(|(id, oid)| folders.get(id.as_str()) != Some(oid))
        {
            return Err(invalid("skills", "inconsistent Git tree"));
        }
        manifest.skills = strict.into_keys().collect();
    }
    if selection.include.contains(&Include::Models) {
        models(&claude, &codex, manifest, &mut sources)?;
    }
    if selection.include.contains(&Include::SessionStart) {
        manifest.session_start.clear();
    }
    for (&kind, path) in &selection.scripts {
        let root = match kind {
            SessionStart::Claude => &claude,
            SessionStart::Codex => &codex,
        };
        let file = ctx.cwd.join(path);
        let bytes = sources
            .read(root, &file, kind.path(), Some(BLOB_LIMIT))?
            .ok_or_else(|| invalid(kind.path(), "missing local script"))?;
        sources.blobs.insert(kind.path().to_owned(), bytes);
        manifest.session_start.push(kind);
    }
    Ok(sources)
}

type Edits = BTreeMap<String, Option<Vec<u8>>>;

fn prepare(
    ctx: &Ctx,
    home: &Utf8Path,
    repo: &Utf8Path,
    selection: &Selection<'_>,
) -> Result<(Preview, Edits), Failure> {
    let branch = checked_branch(repo)?;
    let pinned = Pinned::open(repo, "HEAD")?;
    let old = pinned.manifest()?;
    let mut manifest = old.clone().unwrap_or_default();
    let sources = gather(ctx, home, &pinned, selection, &mut manifest)?;
    let mut bytes =
        serde_json::to_vec_pretty(&manifest).map_err(|_| invalid(MANIFEST_PATH, "format"))?;
    bytes.push(b'\n');
    parse_manifest(&bytes).map_err(|error| invalid(MANIFEST_PATH, &error.to_string()))?;
    pinned.assets(&manifest, &sources.blobs)?;
    // The diff prunes identical blobs. Bind every selected blob before pruning.
    let selected_hashes: BTreeMap<_, _> = sources
        .blobs
        .iter()
        .map(|(path, bytes)| (path.clone(), hash::bytes(bytes)))
        .collect();
    let mut edits = Edits::new();
    if !selection.include.is_empty() {
        if old.as_ref() != Some(&manifest) {
            edits.insert(MANIFEST_PATH.to_owned(), Some(bytes));
        }
        if let Some(old) = &old {
            for kind in &old.instructions {
                if !manifest.instructions.contains(kind) {
                    edits.insert(kind.path().to_owned(), None);
                }
            }
        }
        edits.extend(
            sources
                .blobs
                .into_iter()
                .map(|(path, bytes)| (path, Some(bytes))),
        );
    }
    let diff = changes(&pinned, &mut edits, home)?;
    let mut preview = Preview {
        head: pinned.oid.to_string(),
        branch,
        include: selection.include.clone(),
        manifest,
        origins: sources.origins,
        diff,
        fingerprint: String::new(),
        commit: None,
    };
    let evidence = serde_json::to_vec(&(&preview, &selected_hashes))
        .map_err(|_| invalid(MANIFEST_PATH, "preview format"))?;
    preview.fingerprint = hash::bytes(&evidence);
    Ok((preview, edits))
}

fn changes(pinned: &Pinned, edits: &mut Edits, home: &Utf8Path) -> Result<Vec<Change>, Failure> {
    let sanitize = SanitizeContext::new(home.to_owned(), Vec::new());
    let mut diff = Vec::new();
    for (path, after) in &*edits {
        let (before, executable) = pinned
            .previous(
                path,
                if path == MANIFEST_PATH {
                    crate::domain::harness_profile::MANIFEST_LIMIT
                } else {
                    BLOB_LIMIT
                },
            )?
            .map_or((None, false), |(bytes, executable)| {
                (Some(bytes), executable)
            });
        if &before != after || (executable && after.is_some()) {
            diff.push(Change {
                path: path.clone(),
                before: before
                    .as_deref()
                    .map(|bytes| evidence(bytes, executable, &sanitize)),
                after: after
                    .as_deref()
                    .map(|bytes| evidence(bytes, false, &sanitize)),
            });
        }
    }
    let paths: BTreeSet<_> = diff.iter().map(|change| &change.path).collect();
    edits.retain(|path, _| paths.contains(path));
    Ok(diff)
}

fn evidence(bytes: &[u8], executable: bool, sanitize: &SanitizeContext) -> Content {
    let sanitized = std::str::from_utf8(bytes)
        .ok()
        .and_then(|text| redact_text(text, sanitize, sanitize.body_limit).ok());
    Content {
        size: bytes.len(),
        sha256: hash::bytes(bytes),
        executable,
        sanitized,
    }
}
