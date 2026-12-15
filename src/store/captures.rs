//! Local storage for request captures. Callers supply content with auth headers removed.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs::{self, DirBuilder, File};
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

use rustix::fd::OwnedFd;
use rustix::fs::{self as at, AtFlags, Dir, FileType, Mode, OFlags};
use rustix::io::Errno;

use crate::domain::name::SessionId;
use crate::store::layout::Layout;

const RETENTION: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// Create an owner-only session directory under the hall's capture root.
///
/// # Errors
///
/// Returns an error if a directory cannot be created or the capture path is
/// occupied by a symlink, a non-directory, or a directory open to other users.
pub fn create_session_dir(layout: &Layout, id: &SessionId) -> io::Result<PathBuf> {
    let root = layout.captures_dir();
    let context = layout.ivar_dir().join("context");
    let ivar = layout.ivar_dir();
    ensure_dir(ivar.as_std_path())?;
    ensure_dir(context.as_std_path())?;
    ensure_dir(root.as_std_path())?;
    let session = root.join(id.as_str()).into_std_path_buf();
    ensure_dir(&session)?;
    for path in [root.as_std_path(), session.as_path()] {
        if fs::symlink_metadata(path)?.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                format!("{} allows group or other access", path.display()),
            ));
        }
    }
    Ok(session)
}

fn ensure_dir(path: &Path) -> io::Result<()> {
    match DirBuilder::new().mode(0o700).create(path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            if fs::symlink_metadata(path)?.is_dir() {
                Ok(())
            } else {
                Err(error)
            }
        }
        result => result,
    }
}

/// Open a new owner-only file for a capture in this session.
///
/// # Errors
///
/// Returns an error for an invalid file name or if creation fails, including
/// when the named file already exists.
pub fn create_file(layout: &Layout, id: &SessionId, name: &str) -> io::Result<File> {
    let mut components = Path::new(name).components();
    if !matches!(components.next(), Some(Component::Normal(part)) if part == name)
        || components.next().is_some()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a capture file name",
        ));
    }
    create_file_in(&open_session_dir(layout, id)?, name)
}

fn open_session_dir(layout: &Layout, id: &SessionId) -> io::Result<OwnedFd> {
    create_session_dir(layout, id)?;
    let root = capture_root(layout)?;
    let dir = at::openat(&root, id.as_str(), DIRECTORY_FLAGS, Mode::empty())?;
    for fd in [&root, &dir] {
        if at::fstat(fd)?.st_mode & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "capture directory allows group or other access",
            ));
        }
    }
    Ok(dir)
}

fn create_file_in(dir: &OwnedFd, name: &str) -> io::Result<File> {
    Ok(at::openat(
        dir,
        name,
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
        Mode::RUSR | Mode::WUSR,
    )?
    .into())
}

/// List the capture session directories. An absent store is empty.
///
/// # Errors
///
/// Returns an error if the capture tree cannot be read or a path component
/// is occupied by a symlink or other non-directory.
pub fn list(layout: &Layout) -> io::Result<Vec<PathBuf>> {
    Ok(CaptureSessions::open(layout)?
        .into_iter()
        .flat_map(|sessions| {
            sessions
                .names
                .into_iter()
                .map(move |name| sessions.path.join(name))
        })
        .collect())
}

const DIRECTORY_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

fn capture_root(layout: &Layout) -> io::Result<OwnedFd> {
    let root = layout.captures_dir();
    let mut components = root.as_std_path().components();
    let first = components
        .next()
        .map_or(OsStr::new("."), |part| part.as_os_str());
    let mut dir = at::open(first, DIRECTORY_FLAGS, Mode::empty())?;
    for component in components {
        dir = at::openat(&dir, component.as_os_str(), DIRECTORY_FLAGS, Mode::empty())?;
    }
    Ok(dir)
}

#[derive(Debug)]
pub(crate) struct CaptureSessions {
    root: OwnedFd,
    // Used for display only. Lookups below the capture root use its descriptor.
    path: PathBuf,
    names: Vec<OsString>,
}

impl CaptureSessions {
    pub(crate) fn open(layout: &Layout) -> io::Result<Option<Self>> {
        let root = match capture_root(layout) {
            Ok(root) => root,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut names = Vec::new();
        for entry in Dir::read_from(&root)? {
            let entry = entry?;
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            match at::statat(&root, name, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) if FileType::from_raw_mode(stat.st_mode) == FileType::Directory => {
                    names.push(OsStr::from_bytes(name.to_bytes()).to_os_string());
                }
                Ok(_) | Err(Errno::NOENT) => {}
                Err(error) => return Err(error.into()),
            }
        }
        names.sort();
        Ok((!names.is_empty()).then_some(Self {
            root,
            path: layout.captures_dir().into_std_path_buf(),
            names,
        }))
    }
}

/// List the regular capture files in one session. An absent session is empty.
///
/// # Errors
///
/// Returns an error when the capture tree cannot be read.
pub fn list_files(layout: &Layout, id: &SessionId) -> io::Result<Vec<PathBuf>> {
    let root = match capture_root(layout) {
        Ok(root) => root,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let dir = match at::openat(&root, id.as_str(), DIRECTORY_FLAGS, Mode::empty()) {
        Ok(dir) => dir,
        Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let path = layout.captures_dir().join(id.as_str()).into_std_path_buf();
    let mut files = Vec::new();
    for entry in Dir::read_from(&dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        let stat = at::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile {
            files.push(path.join(OsStr::from_bytes(name.to_bytes())));
        }
    }
    files.sort();
    Ok(files)
}

/// The most one capture file may hold when read back: the proxy bounds what it
/// writes, so a larger file was not written by ivar.
const READ_LIMIT: u64 = 256 * 1024 * 1024;

/// Read one capture file listed by [`list_files`]. A symlink is refused.
///
/// # Errors
///
/// Returns an error if the file cannot be opened without following a symlink,
/// is not a regular file, is larger than the read limit, or cannot be read.
pub fn read_file(path: &Path) -> io::Result<Vec<u8>> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;

    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(OFlags::NOFOLLOW.bits().cast_signed())
        .open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > READ_LIMIT {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "not a readable capture file",
        ));
    }
    let mut bytes = Vec::new();
    file.take(READ_LIMIT).read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[derive(Debug, Default)]
pub struct Deletion {
    pub deleted: usize,
    pub errors: Vec<(PathBuf, io::Error)>,
}

/// Delete every capture session, counting complete removals and collecting failures.
pub fn forget(layout: &Layout) -> Deletion {
    match CaptureSessions::open(layout) {
        Ok(Some(sessions)) => delete(sessions, |_, _| Ok(true)),
        Ok(None) => Deletion::default(),
        Err(error) => Deletion {
            deleted: 0,
            errors: vec![(layout.captures_dir().into_std_path_buf(), error)],
        },
    }
}

/// Delete inactive sessions whose newest regular capture file is past retention.
/// A directory without regular files has no capture timestamp and is kept.
pub(crate) fn purge(
    sessions: CaptureSessions,
    active: &HashSet<String>,
    now: SystemTime,
) -> Deletion {
    let Some(cutoff) = now.checked_sub(RETENTION) else {
        return Deletion::default();
    };
    let cutoff = match cutoff.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(duration) => duration.as_nanos().cast_signed(),
        Err(error) => -error.duration().as_nanos().cast_signed(),
    };
    delete(sessions, |name, dir| {
        if name.to_str().is_some_and(|name| active.contains(name)) {
            return Ok(false);
        }

        let mut found_file = false;
        for entry in Dir::read_from(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            let stat = at::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
            if FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile {
                found_file = true;
                let modified =
                    i128::from(stat.st_mtime) * 1_000_000_000 + i128::from(stat.st_mtime_nsec);
                if modified >= cutoff {
                    return Ok(false);
                }
            }
        }
        Ok(found_file)
    })
}

fn delete(
    sessions: CaptureSessions,
    should_delete: impl Fn(&OsStr, &OwnedFd) -> io::Result<bool>,
) -> Deletion {
    let mut result = Deletion::default();
    for name in sessions.names {
        let removed = (|| {
            let dir = match at::openat(&sessions.root, &name, DIRECTORY_FLAGS, Mode::empty()) {
                Ok(dir) => dir,
                Err(Errno::NOENT | Errno::NOTDIR | Errno::LOOP) => return Ok(false),
                Err(error) => return Err(error.into()),
            };
            if !should_delete(&name, &dir)? {
                return Ok(false);
            }
            remove_directory(&sessions.root, &name, &dir)?;
            Ok::<_, io::Error>(true)
        })();
        match removed {
            Ok(true) => result.deleted += 1,
            Ok(false) => {}
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    && matches!(
                        at::statat(&sessions.root, &name, AtFlags::SYMLINK_NOFOLLOW),
                        Err(Errno::NOENT)
                    ) => {}
            Err(error) => result.errors.push((sessions.path.join(name), error)),
        }
    }
    result
}

fn remove_directory(parent: &OwnedFd, name: &OsStr, dir: &OwnedFd) -> io::Result<()> {
    for entry in Dir::read_from(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        if matches!(name.to_bytes(), b"." | b"..") {
            continue;
        }
        match at::openat(dir, name, DIRECTORY_FLAGS, Mode::empty()) {
            Ok(child) => {
                remove_directory(dir, OsStr::from_bytes(name.to_bytes()), &child)?;
            }
            Err(Errno::NOTDIR | Errno::LOOP) => match at::unlinkat(dir, name, AtFlags::empty()) {
                Ok(()) | Err(Errno::NOENT) => {}
                Err(error) => return Err(error.into()),
            },
            Err(Errno::NOENT) => {}
            Err(error) => return Err(error.into()),
        }
    }

    // A rename can replace the name while the descriptor still refers to the
    // original directory. Check its identity before removing the parent entry.
    let opened = at::fstat(dir)?;
    let current = at::statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if (opened.st_dev, opened.st_ino) != (current.st_dev, current.st_ino) {
        return Err(io::Error::other("capture directory changed during removal"));
    }
    at::unlinkat(parent, name, AtFlags::REMOVEDIR)?;
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/unit/store/captures.rs"]
mod tests;

/// Serve the opt-in capture proxy on a bound port, writing through this
/// session's capture store. Only requests under `/<token>` are served.
///
/// # Errors
/// Returns an error if the listener thread cannot start.
pub fn serve_proxy(
    layout: Layout,
    session: SessionId,
    bound: crate::infra::capture_proxy::Bound,
    upstream: crate::infra::capture_proxy::Upstream,
    token: String,
) -> io::Result<crate::infra::capture_proxy::Proxy> {
    bound.serve(upstream, token, move |exchange| {
        write_exchange(&layout, &session, &exchange)
    })
}

pub(crate) fn write_exchange(
    layout: &Layout,
    session: &SessionId,
    exchange: &crate::infra::capture_proxy::Exchange,
) -> io::Result<()> {
    use crate::domain::context::capture::{Envelope, Metadata, file_base};
    use crate::infra::json::to_canonical_string;

    let time = exchange
        .timestamp
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let base = file_base(
        i64::try_from(time.as_secs()).unwrap_or(i64::MAX),
        time.subsec_millis(),
        exchange.sequence,
    );
    let meta = Metadata {
        schema_version: 1,
        provider: exchange.upstream.provider(),
        upstream: exchange.upstream.base(),
        ivar_session_id: session.as_str(),
        method: exchange.method.as_str(),
        path: &exchange.path,
        status: exchange.status,
        header_names: &exchange.header_names,
        complete: exchange.complete,
        response_request_id: exchange.response_request_id.as_deref(),
    };
    let envelope = Envelope::new(meta, exchange.encoding.as_deref(), &exchange.request);
    let metadata_json = to_canonical_string(&envelope.meta).map_err(io::Error::other)?;
    let markdown = envelope
        .markdown(metadata_json.trim_end(), &exchange.response)
        .map_err(io::Error::other)?;
    let json = to_canonical_string(&envelope).map_err(io::Error::other)?;
    let dir = open_session_dir(layout, session)?;
    write_capture_files(
        &dir,
        [
            ("response.txt", exchange.response.as_slice()),
            ("request.json", json.as_bytes()),
            ("md", markdown.as_bytes()),
        ]
        .into_iter()
        .map(|(extension, bytes)| (format!("{base}.{extension}"), bytes)),
    )
}

fn write_capture_files<'a>(
    dir: &OwnedFd,
    files: impl IntoIterator<Item = (String, &'a [u8])>,
) -> io::Result<()> {
    let mut created = Vec::new();
    let result = (|| {
        for (name, bytes) in files {
            let mut file = create_file_in(dir, &name)?;
            created.push(name);
            file.write_all(bytes)?;
        }
        Ok(())
    })();
    if result.is_err() {
        for name in created {
            let _ = at::unlinkat(dir, name, AtFlags::empty());
        }
    }
    result
}
