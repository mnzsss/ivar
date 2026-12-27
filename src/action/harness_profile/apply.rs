//! Confirm and transact a native profile projection under the global lock.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};

use camino::{Utf8Path, Utf8PathBuf};
use serde::{Deserialize, Serialize};

use super::preview::{self, report};
use super::{PlannedTarget, ProfileOperation, ProfilePlan, TargetValue, home, recovery};
use crate::action::Ctx;
use crate::error::{Failure, Outcome, Report, WriteHuman};
use crate::infra::{fs as ifs, hash};
use crate::store::harness_profile::{ProfileAsset, ProfileRevision, read_revision, receipt, state};
use crate::store::layout::GlobalLayout;

#[derive(Debug, Serialize)]
pub struct ProfileReceipt {
    operation: state::Operation,
    fingerprint: String,
    revision: Option<String>,
    receipt_id: Option<String>,
    targets: Vec<ReportedTarget>,
    unsupported: Vec<String>,
}

#[derive(Debug, Serialize)]
struct ReportedTarget {
    path: Utf8PathBuf,
    action: &'static str,
}

impl WriteHuman for ProfileReceipt {
    fn write_human(&self, writer: &mut impl Write) -> io::Result<()> {
        if let Some(revision) = &self.revision {
            writeln!(writer, "Active profile revision {revision}")?;
        } else {
            writeln!(writer, "No active profile")?;
        }
        for target in &self.targets {
            writeln!(writer, "{} {:?}", target.action, target.path.as_str())?;
        }
        Ok(())
    }
}

#[derive(Debug)]
struct ApplyFailure {
    cause: io::Error,
    unrestored: Vec<Utf8PathBuf>,
}

fn apply_change_set(
    changes: &[PlannedTarget],
    mut write_value: impl FnMut(&Utf8Path, &TargetValue) -> io::Result<()>,
) -> Result<(), ApplyFailure> {
    for (index, change) in changes.iter().enumerate() {
        if let Err(cause) = write_value(&change.path, &change.after) {
            let unrestored = changes
                .iter()
                .take(index)
                .rev()
                .filter(|previous| write_value(&previous.path, &previous.before).is_err())
                .map(|previous| previous.path.clone())
                .collect();
            return Err(ApplyFailure { cause, unrestored });
        }
    }
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum RecoveryAction {
    Keep,
    Restore,
    Conflict,
}

fn recover_target(
    current: &TargetValue,
    before: &TargetValue,
    after: &TargetValue,
) -> RecoveryAction {
    if current == before {
        RecoveryAction::Keep
    } else if current == after {
        RecoveryAction::Restore
    } else {
        RecoveryAction::Conflict
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    schema: u32,
    transaction_id: String,
    #[serde(deserialize_with = "Option::deserialize")]
    old_active: Option<receipt::Pointer>,
    receipt_id: String,
    targets: Vec<JournalTarget>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct JournalTarget {
    path: Utf8PathBuf,
    preimage: receipt::Descriptor,
    postimage: receipt::Descriptor,
}

fn invalid_data() -> io::Error {
    io::Error::from(io::ErrorKind::InvalidData)
}

fn invalid_journal() -> Failure {
    Failure::blocked(
        "profile.invalid_journal",
        "invalid profile recovery journal",
    )
}

fn stale() -> Failure {
    Failure::blocked(
        "profile.stale_preview",
        "profile inputs changed; request a new preview",
    )
}

fn agent_check() -> Result<(), Failure> {
    if std::env::var_os("IVAR_SESSION_ID").is_some_and(|id| !id.is_empty()) {
        return Err(Failure::blocked(
            "profile.agent_session",
            "profile activation and its recovery require a local terminal outside an agent session",
        ));
    }
    Ok(())
}

#[expect(clippy::needless_pass_by_value, reason = "adapter for Result::map_err")]
fn io_failure(error: io::Error) -> Failure {
    Failure::failed("profile.write_failed", error.to_string())
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Ensure a path's parent is still canonical, including ancestors that may
/// not have existed during the preview.
fn check_parent(path: &Utf8Path) -> io::Result<&Utf8Path> {
    if !path.is_absolute()
        || path.components().any(|part| {
            matches!(
                part,
                camino::Utf8Component::ParentDir | camino::Utf8Component::CurDir
            )
        })
    {
        return Err(invalid_data());
    }
    let parent = path.parent().ok_or_else(invalid_data)?;
    let mut ancestor = parent;
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(meta) if meta.is_dir() && ancestor.canonicalize_utf8()? == ancestor => {
                return Ok(parent);
            }
            Ok(_) => return Err(invalid_data()),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                ancestor = ancestor.parent().ok_or_else(invalid_data)?;
            }
            Err(err) => return Err(err),
        }
    }
}

fn read_value(path: &Utf8Path) -> io::Result<TargetValue> {
    check_parent(path)?;
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => {
            #[cfg(unix)]
            let mut file = {
                use rustix::fs::{Mode, OFlags, open};
                File::from(
                    open(
                        path.as_std_path(),
                        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                        Mode::empty(),
                    )
                    .map_err(io::Error::from)?,
                )
            };
            #[cfg(not(unix))]
            let mut file = File::open(path)?;
            if !file.metadata()?.is_file() {
                return Err(invalid_data());
            }
            let mut bytes = Vec::new();
            io::Read::read_to_end(&mut file, &mut bytes)?;
            Ok(TargetValue::File(bytes))
        }
        Ok(meta) if meta.is_symlink() => Ok(TargetValue::Link(path.read_link_utf8()?)),
        Ok(_) => Err(invalid_data()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(TargetValue::Missing),
        Err(err) => Err(err),
    }
}

fn sync_parent(path: &Utf8Path) -> io::Result<()> {
    File::open(path.parent().ok_or_else(invalid_data)?)?.sync_all()
}

fn create_parents(parent: &Utf8Path, private: bool) -> io::Result<()> {
    match fs::symlink_metadata(parent) {
        Ok(meta) if meta.is_dir() && parent.canonicalize_utf8()? == parent => Ok(()),
        Ok(_) => Err(invalid_data()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            create_parents(parent.parent().ok_or_else(invalid_data)?, private)?;
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            if private {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(parent)?;
            sync_parent(parent)
        }
        Err(err) => Err(err),
    }
}

fn write_file(path: &Utf8Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
    }
    file.sync_all()
}

fn native_mode(path: &Utf8Path) -> u32 {
    #[cfg(unix)]
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.is_file()
    {
        use std::os::unix::fs::PermissionsExt;
        return meta.permissions().mode() & 0o7777;
    }
    0o600
}

/// Stage in a distinct sibling, recheck the immediate precondition, then
/// perform the single native rename or removal.
fn replace(
    path: &Utf8Path,
    expected: &TargetValue,
    value: &TargetValue,
    private: bool,
) -> io::Result<()> {
    let parent = check_parent(path)?;
    if read_value(path)? != *expected {
        return Err(invalid_data());
    }
    if expected == value {
        return Ok(());
    }
    if *value == TargetValue::Missing {
        return fs::remove_file(path);
    }
    create_parents(parent, private)?;
    let stage = tempfile::tempdir_in(parent)?;
    let staged = Utf8Path::from_path(stage.path())
        .ok_or_else(invalid_data)?
        .join("entry");
    match value {
        TargetValue::File(bytes) => write_file(
            &staged,
            bytes,
            if private { 0o600 } else { native_mode(path) },
        )?,
        TargetValue::Link(target) => symlink(target, &staged)?,
        TargetValue::Missing => return Err(invalid_data()),
    }
    if read_value(path)? != *expected {
        return Err(invalid_data());
    }
    fs::rename(staged, path)
}

#[cfg(unix)]
fn symlink(target: &Utf8Path, path: &Utf8Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, path)
}

#[cfg(not(unix))]
fn symlink(_target: &Utf8Path, _path: &Utf8Path) -> io::Result<()> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

fn persist(layout: &GlobalLayout, relative: &str, bytes: &[u8]) -> Result<(), Failure> {
    state::confined(layout.root(), relative).map_err(io_failure)?;
    let path = layout.root().join(relative);
    let old = read_value(&path).map_err(io_failure)?;
    replace(&path, &old, &TargetValue::File(bytes.to_vec()), true).map_err(io_failure)?;
    sync_parent(&path).map_err(io_failure)
}

fn persist_json(
    layout: &GlobalLayout,
    relative: &str,
    value: &impl Serialize,
) -> Result<(), Failure> {
    let bytes = serde_json::to_vec(value)
        .map_err(|_| receipt::conflict("could not encode local profile state"))?;
    persist(layout, relative, &bytes)
}

fn save_image(
    layout: &GlobalLayout,
    relative: &str,
    value: &TargetValue,
) -> Result<receipt::Descriptor, Failure> {
    Ok(match value {
        TargetValue::Missing => receipt::Descriptor::Missing {},
        TargetValue::Link(target) => receipt::Descriptor::Link {
            target: target.to_string(),
        },
        TargetValue::File(bytes) => {
            persist(layout, relative, bytes)?;
            receipt::Descriptor::File {
                sha256: hash::bytes(bytes),
            }
        }
    })
}

fn save_receipt(layout: &GlobalLayout, plan: &ProfilePlan, id: &str) -> Result<(), Failure> {
    let folder = format!("profile/receipts/{id}");
    let changes: BTreeMap<_, _> = plan
        .changes
        .iter()
        .map(|change| (change.path.as_path(), change))
        .collect();
    let mut targets = Vec::new();
    for (index, item) in plan.managed_elements.iter().enumerate() {
        let save =
            |field, value| save_image(layout, &format!("{folder}/images/{index}/{field}"), value);
        let unchanged;
        let (file_before, file_after) = if let Some(change) = changes.get(item.path.as_path()) {
            (&change.before, &change.after)
        } else {
            unchanged = read_value(&item.path).map_err(io_failure)?;
            (&unchanged, &unchanged)
        };
        targets.push(receipt::RawTarget {
            provider: item.provider,
            kind: item.kind,
            skill_id: item.skill_id.clone(),
            path: item.path.clone(),
            before: save("before", &item.before)?,
            after: save("after", &item.after)?,
            file_before: save("file_before", file_before)?,
            file_after: save("file_after", file_after)?,
        });
    }
    persist_json(
        layout,
        &format!("{folder}/receipt.json"),
        &receipt::RawReceipt {
            schema: 1,
            receipt_id: id.to_owned(),
            repo_identity: plan.repo_identity.clone(),
            oid: plan.revision.clone(),
            prior_receipt_id: plan.active_receipt_id.clone(),
            operation: receipt::Recorded::Apply,
            targets,
        },
    )?;
    receipt::read_receipt(layout, id)?;
    Ok(())
}

fn prepare_journal(
    layout: &GlobalLayout,
    plan: &ProfilePlan,
    transaction_id: String,
    old_active: Option<receipt::Pointer>,
    receipt_id: String,
) -> Result<Journal, Failure> {
    let mut targets = Vec::new();
    for (index, change) in plan.changes.iter().enumerate() {
        let folder = format!("profile/journal/{transaction_id}/{index}");
        targets.push(JournalTarget {
            path: change.path.clone(),
            preimage: save_image(layout, &format!("{folder}/preimage"), &change.before)?,
            postimage: save_image(layout, &format!("{folder}/postimage"), &change.after)?,
        });
    }
    Ok(Journal {
        schema: 1,
        transaction_id,
        old_active,
        receipt_id,
        targets,
    })
}

fn cleanup(layout: &GlobalLayout, id: &str) -> Result<(), Failure> {
    let path = state::journal_path(layout);
    fs::remove_file(&path)
        .and_then(|()| sync_parent(&path))
        .map_err(io_failure)?;
    let _ = fs::remove_dir_all(layout.root().join(format!("profile/journal/{id}")));
    Ok(())
}

fn read_plan(
    ctx: &Ctx,
    layout: &GlobalLayout,
    fingerprint: &str,
    operation: state::Operation,
) -> Result<ProfilePlan, Failure> {
    let record = state::read_preview(layout, fingerprint)?;
    if record.operation != operation {
        return Err(Failure::blocked(
            "profile.invalid_preview",
            "preview belongs to a different operation",
        ));
    }
    let plan = match record.request.revision {
        Some(revision) => preview::preview_revision(ctx, &revision),
        None => preview::preview_rollback(ctx),
    }
    .map_err(|_| stale())?
    .value;
    if plan.fingerprint != fingerprint || !plan.conflicts.is_empty() || !plan.unsupported.is_empty()
    {
        return Err(stale());
    }
    Ok(plan)
}

fn active_for(receipt: &receipt::Receipt) -> receipt::Active {
    receipt::Active {
        repo_identity: receipt.repo_identity.clone(),
        oid: receipt.oid.clone(),
        receipt_id: receipt.receipt_id.clone(),
    }
}

fn output(
    plan: ProfilePlan,
    operation: state::Operation,
    active: Option<receipt::Active>,
) -> ProfileReceipt {
    ProfileReceipt {
        operation,
        fingerprint: plan.fingerprint,
        revision: active.as_ref().map(|active| active.oid.clone()),
        receipt_id: active.map(|active| active.receipt_id),
        targets: plan
            .changes
            .into_iter()
            .map(|change| ReportedTarget {
                path: change.path,
                action: report::action(&change.before, &change.after),
            })
            .collect(),
        unsupported: plan.unsupported,
    }
}

/// Apply or undo a reviewed projection.
///
/// # Errors
///
/// Refuses stale previews, pending recovery and executable changes without
/// interactive approval. Reports native conflicts and transaction I/O failures.
pub fn apply(ctx: &Ctx, fingerprint: &str, operation: ProfileOperation) -> Outcome<ProfileReceipt> {
    let layout = GlobalLayout::at(&home(ctx)?);
    let _lock = ifs::lock_exclusive(&layout.lock())?;
    if state::journal_pending(&layout) {
        return Err(recovery());
    }
    agent_check()?;
    let operation = match operation {
        ProfileOperation::Apply => state::Operation::Apply,
        ProfileOperation::Rollback => state::Operation::Rollback,
    };
    let plan = read_plan(ctx, &layout, fingerprint, operation)?;
    let pointer_path = layout.root().join("profile/active.json");
    let old_bytes = read_value(&pointer_path).map_err(io_failure)?;
    let old = receipt::read_active(&layout)?;
    let active = old.as_ref().and_then(|pointer| pointer.active.as_ref());
    let prior = if operation == state::Operation::Rollback {
        let active = active.ok_or_else(stale)?;
        let receipt = receipt::read_receipt(&layout, &active.receipt_id)?;
        receipt
            .prior_receipt_id
            .as_deref()
            .map(|id| receipt::read_receipt(&layout, id))
            .transpose()?
    } else {
        None
    };
    if let Some(prior) = &prior {
        preview::validate_receipt(ctx, prior)?;
    }
    let reuses_native_reference = plan.managed_elements.iter().any(|item| {
        item.before == item.after
            && item.after != TargetValue::Missing
            && matches!(
                item.kind,
                receipt::Kind::SessionStart | receipt::Kind::Skill
            )
    });
    let must_exist = operation == state::Operation::Rollback || reuses_native_reference;
    let unchanged = operation == state::Operation::Apply
        && plan.changes.is_empty()
        && active.is_some_and(|active| active.oid == plan.revision);
    let snapshots = prepare_snapshots(ctx, &layout, &plan, prior.as_ref(), !unchanged)?;
    snapshots.check(&layout, must_exist)?;
    if unchanged {
        return Ok(Report::new(output(plan, operation, active.cloned())));
    }
    let approval = approve(ctx, &layout, &plan, &snapshots)?;
    let plan = read_plan(ctx, &layout, fingerprint, operation).map_err(|_| stale())?;
    if old != receipt::read_active(&layout)?
        || old_bytes != read_value(&pointer_path).map_err(io_failure)?
        || approval != approval_evidence(&layout, &plan, &snapshots)?
    {
        return Err(stale());
    }
    snapshots.verify_or_install(&layout, must_exist)?;
    let transaction_id = new_id();
    let receipt_id = if operation == state::Operation::Apply {
        new_id()
    } else {
        active.ok_or_else(stale)?.receipt_id.clone()
    };
    let journal = prepare_journal(
        &layout,
        &plan,
        transaction_id.clone(),
        old,
        receipt_id.clone(),
    )?;
    let active = if operation == state::Operation::Apply {
        save_receipt(&layout, &plan, &receipt_id)?;
        Some(active_for(&receipt::read_receipt(&layout, &receipt_id)?))
    } else {
        prior.as_ref().map(active_for)
    };
    let path = state::journal_path(&layout);
    let bytes = serde_json::to_vec(&journal).map_err(|_| invalid_journal())?;
    replace(
        &path,
        &TargetValue::Missing,
        &TargetValue::File(bytes),
        true,
    )
    .and_then(|()| sync_parent(&path))
    .map_err(|_| recovery())?;
    write_native(&layout, &transaction_id, &plan)?;
    let pointer = receipt::Pointer {
        schema: 1,
        transaction_id: transaction_id.clone(),
        active: active.clone(),
    };
    let bytes = serde_json::to_vec(&pointer).map_err(|_| recovery())?;
    replace(&pointer_path, &old_bytes, &TargetValue::File(bytes), true)
        .and_then(|()| sync_parent(&pointer_path))
        .map_err(|_| recovery())?;
    cleanup(&layout, &transaction_id)?;
    Ok(Report::new(output(plan, operation, active)))
}

fn write_native(
    layout: &GlobalLayout,
    transaction_id: &str,
    plan: &ProfilePlan,
) -> Result<(), Failure> {
    let changes: BTreeMap<_, _> = plan
        .changes
        .iter()
        .map(|change| (change.path.as_path(), change))
        .collect();
    if let Err(failure) = apply_change_set(&plan.changes, |path, value| {
        let change = changes.get(path).ok_or_else(invalid_data)?;
        let expected = if *value == change.after {
            &change.before
        } else {
            &change.after
        };
        replace(path, expected, value, false)
    }) {
        if failure.unrestored.is_empty() {
            for change in &plan.changes {
                if change.path.parent().is_some_and(Utf8Path::is_dir) {
                    sync_parent(&change.path).map_err(|_| recovery())?;
                }
            }
            cleanup(layout, transaction_id)?;
            return Err(io_failure(failure.cause));
        }
        return Err(recovery().actual(format!("unrestored paths: {:?}", failure.unrestored)));
    }
    for change in &plan.changes {
        sync_parent(&change.path).map_err(|_| recovery())?;
    }
    Ok(())
}

type Assets = BTreeMap<String, ProfileAsset>;

struct Snapshots {
    revision: Option<String>,
    assets: Assets,
}

impl Snapshots {
    fn check(&self, layout: &GlobalLayout, must_exist: bool) -> Result<bool, Failure> {
        let Some(oid) = &self.revision else {
            return Ok(true);
        };
        if self.assets.is_empty() {
            return Ok(true);
        }
        let relative = format!("profile/snapshots/{oid}");
        let root = layout.root().join(&relative);
        match state::confined(layout.root(), &relative) {
            Ok(Some(meta)) if meta.is_dir() => match difference(&self.assets, &root) {
                None => Ok(true),
                Some(path) => Err(receipt::conflict(&format!(
                    "{:?} differs from the reviewed revision",
                    root.join(path).as_str()
                ))),
            },
            Ok(None) if !must_exist => Ok(false),
            _ => Err(receipt::conflict(
                "the snapshot of the reviewed revision is missing",
            )),
        }
    }

    fn verify_or_install(&self, layout: &GlobalLayout, must_exist: bool) -> Result<(), Failure> {
        if self.check(layout, must_exist)? {
            return Ok(());
        }
        let oid = self
            .revision
            .as_ref()
            .ok_or_else(|| receipt::conflict("missing snapshot revision"))?;
        let relative = format!("profile/snapshots/{oid}");
        let root = layout.root().join(&relative);
        let parent = check_parent(&root).map_err(io_failure)?;
        create_parents(parent, true).map_err(io_failure)?;
        let stage = tempfile::tempdir_in(parent).map_err(io_failure)?;
        let staged = Utf8Path::from_path(stage.path())
            .ok_or_else(|| io_failure(invalid_data()))?
            .join("snapshot");
        create_parents(&staged, true).map_err(io_failure)?;
        for (name, asset) in &self.assets {
            let path = staged.join(name);
            match asset {
                ProfileAsset::Directory => create_parents(&path, true).map_err(io_failure)?,
                ProfileAsset::File { bytes, executable } => {
                    create_parents(
                        path.parent().ok_or_else(|| io_failure(invalid_data()))?,
                        true,
                    )
                    .map_err(io_failure)?;
                    write_file(&path, bytes, if *executable { 0o700 } else { 0o600 })
                        .and_then(|()| sync_parent(&path))
                        .map_err(io_failure)?;
                }
                ProfileAsset::Symlink { .. } => {}
            }
        }
        for (name, asset) in &self.assets {
            if let ProfileAsset::Symlink { target } = asset {
                let path = staged.join(name);
                symlink(Utf8Path::new(target), &path)
                    .and_then(|()| sync_parent(&path))
                    .map_err(io_failure)?;
            }
        }
        if state::confined(layout.root(), &relative)
            .map_err(io_failure)?
            .is_some()
        {
            return Err(receipt::conflict("snapshot appeared during preparation"));
        }
        fs::rename(staged, &root)
            .and_then(|()| sync_parent(&root))
            .map_err(io_failure)
    }
}

/// The first path of an installed snapshot that is not as the revision holds
/// it, apart from what programs leave behind.
fn difference(expected: &Assets, root: &Utf8Path) -> Option<String> {
    fn same(asset: &ProfileAsset, path: &Utf8Path) -> io::Result<bool> {
        let meta = fs::symlink_metadata(path)?;
        Ok(match asset {
            ProfileAsset::Directory => meta.is_dir(),
            ProfileAsset::File { bytes, executable } => {
                let mode = native_mode(path);
                meta.is_file()
                    && meta.len() == bytes.len() as u64
                    && (mode & 0o100 != 0) == *executable
                    && mode & 0o077 == 0
                    && matches!(read_value(path)?, TargetValue::File(actual) if actual == *bytes)
            }
            ProfileAsset::Symlink { target } => {
                meta.is_symlink() && path.read_link_utf8()?.as_str() == target
            }
        })
    }

    let altered = expected
        .iter()
        .find(|(name, asset)| !same(asset, &root.join(name)).unwrap_or(false))
        .map(|(name, _)| name.clone());
    altered.or_else(|| {
        walkdir::WalkDir::new(root)
            .min_depth(1)
            .into_iter()
            .filter_entry(|entry| {
                !hash::LEFT_BY_PROGRAMS
                    .iter()
                    .any(|name| entry.file_name() == *name)
            })
            .map(|entry| {
                let path = Utf8PathBuf::from_path_buf(entry.ok()?.into_path()).ok()?;
                Some(path.strip_prefix(root).ok()?.to_string())
            })
            // An entry that cannot be named is reported as the snapshot itself.
            .map(Option::unwrap_or_default)
            .find(|name| !expected.contains_key(name))
    })
}

fn asset_path(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_owned()
    } else {
        format!("{prefix}/{name}")
    }
}

fn collect_assets(root: &Utf8Path, prefix: &str, assets: &mut Assets) -> io::Result<()> {
    for entry in root.read_dir_utf8()? {
        let entry = entry?;
        let name = asset_path(prefix, entry.file_name());
        let path = entry.path();
        let meta = fs::symlink_metadata(path)?;
        let asset = if meta.is_dir() {
            collect_assets(path, &name, assets)?;
            ProfileAsset::Directory
        } else if meta.is_file() {
            ProfileAsset::File {
                bytes: fs::read(path)?,
                executable: native_mode(path) & 0o100 != 0,
            }
        } else if meta.is_symlink() {
            ProfileAsset::Symlink {
                target: path.read_link_utf8()?.into_string(),
            }
        } else {
            return Err(invalid_data());
        };
        assets.insert(name, asset);
    }
    Ok(())
}

fn snapshot_assets(
    ctx: &Ctx,
    revision: ProfileRevision,
    download: bool,
) -> Result<Assets, Failure> {
    let mut assets = revision.assets;
    assets.retain(|path, _| path.starts_with("skills/") || path.starts_with("profile/hooks/"));
    for folder in ["profile", "profile/hooks", "skills"] {
        if assets.keys().any(|path| {
            path.strip_prefix(folder)
                .is_some_and(|rest| rest.starts_with('/'))
        }) {
            assets.insert(folder.to_owned(), ProfileAsset::Directory);
        }
    }
    for id in &revision.manifest.skills {
        let prefix = format!("skills/{}", id.as_str());
        let header = crate::store::harness_profile::skill_header(&assets, &prefix);
        if let Some(source) = header.and_then(|header| header.source) {
            let global = crate::action::global::Global::read(ctx)?;
            let dir = global.profile_download(ctx, id.as_str(), &source, download)?;
            assets.retain(|name, _| {
                !name
                    .strip_prefix(&prefix)
                    .is_some_and(|rest| rest.starts_with('/'))
            });
            if download {
                let staged = ifs::TempDir::new()?;
                let content = staged.path().join("content");
                let hash = hash::contents(&dir)?;
                ifs::copy_dir_within(&dir, &content, &dir)?;
                if hash::contents(&content)? != hash
                    || global.profile_download(ctx, id.as_str(), &source, false)? != dir
                {
                    return Err(receipt::conflict(
                        "pinned download changed during preparation",
                    ));
                }
                collect_assets(&content, &prefix, &mut assets).map_err(io_failure)?;
            } else {
                collect_assets(&dir, &prefix, &mut assets).map_err(io_failure)?;
            }
        }
    }
    // Finder and Python rewrite their own files in the installed copy.
    assets.retain(|name, _| !hash::left_by_programs(Utf8Path::new(name)));
    Ok(assets)
}

fn prepare_snapshots(
    ctx: &Ctx,
    layout: &GlobalLayout,
    plan: &ProfilePlan,
    prior: Option<&receipt::Receipt>,
    allow_download: bool,
) -> Result<Snapshots, Failure> {
    let oid = match plan.operation {
        ProfileOperation::Apply => Some(plan.revision.as_str()),
        ProfileOperation::Rollback => prior.map(|prior| prior.oid.as_str()),
    };
    let Some(oid) = oid else {
        return Ok(Snapshots {
            revision: None,
            assets: Assets::new(),
        });
    };
    let revision = read_revision(&layout.repo(), oid)
        .map_err(|_| receipt::conflict("snapshot revision is no longer usable"))?;
    let assets = snapshot_assets(
        ctx,
        revision,
        allow_download && plan.operation == ProfileOperation::Apply,
    )?;
    Ok(Snapshots {
        revision: Some(oid.to_owned()),
        assets,
    })
}

fn approve(
    ctx: &Ctx,
    layout: &GlobalLayout,
    plan: &ProfilePlan,
    snapshots: &Snapshots,
) -> Result<Option<String>, Failure> {
    let approval = approval_evidence(layout, plan, snapshots)?;
    if let Some(evidence) = &approval
        && !ctx
            .confirm("Approve these executable profile changes?", Some(evidence))
            .unwrap_or(false)
    {
        return Err(Failure::blocked(
            "profile.approval_required",
            "executable profile changes require local confirmation",
        ));
    }
    Ok(approval)
}

fn approval_evidence(
    layout: &GlobalLayout,
    plan: &ProfilePlan,
    snapshots: &Snapshots,
) -> Result<Option<String>, Failure> {
    let executable: BTreeSet<_> = plan
        .changes
        .iter()
        .filter(|change| change.executable)
        .map(|change| &change.path)
        .collect();
    if executable.is_empty() {
        return Ok(None);
    }
    let oid = snapshots.revision.as_deref().unwrap_or(&plan.revision);
    let root = state::snapshots(layout).join(oid);
    let mut evidence = format!("Profile revision {oid}\n");
    use std::fmt::Write as _;
    for item in plan
        .managed_elements
        .iter()
        .filter(|item| executable.contains(&item.path) && item.before != item.after)
    {
        match item.kind {
            receipt::Kind::SessionStart if matches!(item.after, TargetValue::File(_)) => {
                let name = format!("profile/hooks/{}-session-start.sh", item.provider.as_str());
                let Some(ProfileAsset::File { bytes, .. }) = snapshots.assets.get(&name) else {
                    return Err(receipt::conflict("missing reviewed SessionStart script"));
                };
                let text = std::str::from_utf8(bytes)
                    .map_err(|_| receipt::conflict("invalid script text"))?;
                let _ = writeln!(
                    evidence,
                    "{} destination {:?}, script {:?}, SHA-256 {}",
                    item.provider.as_str(),
                    item.path.as_str(),
                    root.join(name).as_str(),
                    hash::bytes(bytes)
                );
                for line in text.split_inclusive('\n') {
                    let _ = writeln!(
                        evidence,
                        "| {}",
                        report::visible(line.strip_suffix('\n').unwrap_or(line))
                    );
                }
            }
            receipt::Kind::Skill => {
                let TargetValue::Link(target) = &item.after else {
                    continue;
                };
                let _ = writeln!(
                    evidence,
                    "{} destination {:?}, skill {:?}",
                    item.provider.as_str(),
                    item.path.as_str(),
                    target.as_str()
                );
                let local;
                let (assets, prefix) = if let Ok(relative) = target.strip_prefix(&root) {
                    (&snapshots.assets, format!("{relative}/"))
                } else {
                    let id = item.skill_id.as_deref().unwrap_or_default();
                    let Some(found) = replaced_skill(id, target)? else {
                        let _ = writeln!(
                            evidence,
                            "  this folder is gone, so the link will lead nowhere"
                        );
                        continue;
                    };
                    local = found;
                    (&local, String::new())
                };
                for (path, asset) in assets {
                    if let Some(relative) = path.strip_prefix(&prefix)
                        && let ProfileAsset::File {
                            bytes,
                            executable: true,
                        } = asset
                    {
                        let _ = writeln!(
                            evidence,
                            "  {:?} ({} bytes), SHA-256 {}",
                            relative,
                            bytes.len(),
                            hash::bytes(bytes)
                        );
                    }
                }
            }
            _ => {}
        }
    }
    Ok(Some(evidence))
}

/// What the skill a rollback links again holds now, or `None` when it is gone:
/// the link then leads nowhere, as it would had no profile replaced it.
fn replaced_skill(id: &str, target: &Utf8Path) -> Result<Option<Assets>, Failure> {
    let refused = |why: &str| {
        receipt::conflict(&format!(
            "the previous skill `{id}` at {:?} {why}",
            target.as_str()
        ))
    };
    match fs::symlink_metadata(target) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(refused("is not a folder")),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(refused("cannot be read")),
    }
    ifs::links_stay_inside(target)
        .map_err(|_| refused("has a link that leads nowhere or outside the skill"))?;
    let mut assets = Assets::new();
    collect_assets(target, "", &mut assets).map_err(|_| refused("cannot be read"))?;
    Ok(Some(assets))
}

fn load_image(
    layout: &GlobalLayout,
    folder: &str,
    field: &str,
    descriptor: receipt::Descriptor,
) -> Result<TargetValue, Failure> {
    match descriptor {
        receipt::Descriptor::Missing {} => Ok(TargetValue::Missing),
        receipt::Descriptor::Link { target } if !target.is_empty() && !target.contains('\0') => {
            Ok(TargetValue::Link(target.into()))
        }
        receipt::Descriptor::Link { .. } => Err(invalid_journal()),
        receipt::Descriptor::File { sha256 } => {
            let bytes = receipt::state_file(layout, &format!("{folder}/{field}"), true)
                .map_err(|_| invalid_journal())?
                .ok_or_else(invalid_journal)?;
            if sha256 != hash::bytes(&bytes) {
                return Err(invalid_journal());
            }
            Ok(TargetValue::File(bytes))
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ActivationRecovery {
    Committed,
    Reverted,
}

fn recovery_conflict(paths: &[Utf8PathBuf]) -> Failure {
    Failure::blocked("profile.recovery_conflict", "profile transaction state diverged")
        .actual(format!("{paths:?}"))
        .fix(crate::error::FixAction::safe("profile.recover", "Restore each conflicting destination to its previous or planned value and retry recovery.")
            .command("ivar profile recover"))
}

type RecoveryImage = (Utf8PathBuf, TargetValue, TargetValue);

fn recovery_images(
    layout: &GlobalLayout,
    transaction_id: &str,
    targets: Vec<JournalTarget>,
    recorded: &receipt::Receipt,
    rolling_back: bool,
) -> Result<Vec<RecoveryImage>, Failure> {
    let mut images = Vec::new();
    let paths: BTreeMap<_, _> = recorded
        .targets
        .iter()
        .map(|target| (&target.path, target))
        .collect();
    for (index, target) in targets.into_iter().enumerate() {
        let entry = paths.get(&target.path).ok_or_else(invalid_journal)?;
        if images
            .last()
            .is_some_and(|last: &RecoveryImage| last.0 >= target.path)
        {
            return Err(invalid_journal());
        }
        let folder = format!("profile/journal/{}/{index}", transaction_id);
        let before = load_image(layout, &folder, "preimage", target.preimage)?;
        let after = load_image(layout, &folder, "postimage", target.postimage)?;
        if !rolling_back
            && (before != TargetValue::from(&entry.file_before)
                || after != TargetValue::from(&entry.file_after))
        {
            return Err(invalid_journal());
        }
        if before == after
            || [&before, &after].iter().any(|value| {
                (entry.kind == receipt::Kind::Skill && matches!(value, TargetValue::File(_)))
                    || (entry.kind != receipt::Kind::Skill && matches!(value, TargetValue::Link(_)))
            })
        {
            return Err(invalid_journal());
        }
        images.push((target.path, before, after));
    }
    // For rollback, the journal itself records the physical changes. A destination
    // already at its rollback value at planning time has no journal entry.
    if !rolling_back {
        let changed_paths: BTreeSet<_> = recorded
            .targets
            .iter()
            .filter(|target| target.file_before != target.file_after)
            .map(|target| &target.path)
            .collect();
        let journal_paths = images.iter().map(|(path, _, _)| path).collect();
        if changed_paths != journal_paths {
            return Err(invalid_journal());
        }
    }
    Ok(images)
}

pub(super) fn recover_activation(
    ctx: &Ctx,
    layout: &GlobalLayout,
    bytes: &[u8],
) -> Result<ActivationRecovery, Failure> {
    agent_check()?;
    let journal: Journal = serde_json::from_slice(bytes).map_err(|_| invalid_journal())?;
    if journal.schema != 1
        || !receipt::is_receipt_id(&journal.transaction_id)
        || !receipt::is_receipt_id(&journal.receipt_id)
    {
        return Err(invalid_journal());
    }
    let recorded =
        receipt::read_receipt(layout, &journal.receipt_id).map_err(|_| invalid_journal())?;
    preview::validate_receipt(ctx, &recorded).map_err(|_| invalid_journal())?;
    let old_active = journal
        .old_active
        .as_ref()
        .and_then(|pointer| pointer.active.as_ref());
    if let Some(pointer) = &journal.old_active
        && pointer.schema != 1
    {
        return Err(invalid_journal());
    }
    let old_receipt = old_active
        .map(|active| {
            let old =
                receipt::read_receipt(layout, &active.receipt_id).map_err(|_| invalid_journal())?;
            preview::validate_receipt(ctx, &old).map_err(|_| invalid_journal())?;
            if active_for(&old) != *active {
                return Err(invalid_journal());
            }
            Ok(old)
        })
        .transpose()?;
    let rolling_back = old_active.is_some_and(|old| old.receipt_id == recorded.receipt_id);
    let intended = if rolling_back {
        recorded
            .prior_receipt_id
            .as_ref()
            .map(|id| {
                let prior = receipt::read_receipt(layout, id).map_err(|_| invalid_journal())?;
                preview::validate_receipt(ctx, &prior).map_err(|_| invalid_journal())?;
                if prior.repo_identity != recorded.repo_identity {
                    return Err(invalid_journal());
                }
                Ok(active_for(&prior))
            })
            .transpose()?
    } else {
        if recorded.prior_receipt_id.as_deref()
            != old_active.map(|active| active.receipt_id.as_str())
            || old_receipt
                .as_ref()
                .is_some_and(|old| old.repo_identity != recorded.repo_identity)
        {
            return Err(invalid_journal());
        }
        Some(active_for(&recorded))
    };
    let images = recovery_images(
        layout,
        &journal.transaction_id,
        journal.targets,
        &recorded,
        rolling_back,
    )?;
    let pointer = receipt::read_active(layout).map_err(|_| recovery_conflict(&[]))?;
    if pointer
        .as_ref()
        .is_some_and(|p| p.transaction_id == journal.transaction_id)
    {
        if pointer.as_ref().and_then(|p| p.active.as_ref()) != intended.as_ref() {
            return Err(recovery_conflict(&[]));
        }
        sync_parent(&layout.root().join("profile/active.json")).map_err(io_failure)?;
        cleanup(layout, &journal.transaction_id)?;
        return Ok(ActivationRecovery::Committed);
    }
    if pointer != journal.old_active {
        return Err(recovery_conflict(&[]));
    }
    let mut conflicts = Vec::new();
    for (path, before, after) in images.iter().rev() {
        match read_value(path).map(|current| recover_target(&current, before, after)) {
            Ok(RecoveryAction::Keep) => {}
            Ok(RecoveryAction::Restore)
                if replace(path, after, before, false)
                    .and_then(|()| sync_parent(path))
                    .is_ok() => {}
            _ => conflicts.push(path.clone()),
        }
    }
    if !conflicts.is_empty() {
        return Err(recovery_conflict(&conflicts));
    }
    cleanup(layout, &journal.transaction_id)?;
    Ok(ActivationRecovery::Reverted)
}

#[cfg(test)]
#[path = "../../../tests/unit/action/harness_profile/apply.rs"]
mod tests;
