//! Local storage for request captures. Callers supply content with auth headers removed.

use std::collections::HashSet;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime};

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
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(create_session_dir(layout, id)?.join(name))
}

/// List the capture session directories. An absent store is empty.
///
/// # Errors
///
/// Returns an error if the capture tree cannot be read or an ancestor inside
/// the hall is occupied by a symlink or other non-directory.
pub fn list(layout: &Layout) -> io::Result<Vec<PathBuf>> {
    let Some(root) = capture_root(layout)? else {
        return Ok(Vec::new());
    };
    let mut sessions = Vec::new();
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            sessions.push(entry.path());
        }
    }
    sessions.sort();
    Ok(sessions)
}

fn capture_root(layout: &Layout) -> io::Result<Option<camino::Utf8PathBuf>> {
    let root = layout.captures_dir();
    let context = layout.ivar_dir().join("context");
    for path in [layout.ivar_dir(), context, root.clone()] {
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::NotADirectory,
                    format!("{} is not a real directory", path.as_str()),
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        }
    }
    Ok(Some(root))
}

/// List the regular capture files in one session. An absent session is empty.
///
/// # Errors
///
/// Returns an error when the capture tree cannot be read.
pub fn list_files(layout: &Layout, id: &SessionId) -> io::Result<Vec<PathBuf>> {
    let Some(root) = capture_root(layout)? else {
        return Ok(Vec::new());
    };
    let dir = root.join(id.as_str());
    match fs::symlink_metadata(&dir) {
        Ok(metadata) if metadata.is_dir() => {}
        Ok(_) => return Ok(Vec::new()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    }
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(files)
}

#[derive(Debug, Default)]
pub struct Deletion {
    pub deleted: usize,
    pub errors: Vec<(PathBuf, io::Error)>,
}

/// Delete every capture session, counting complete removals and collecting failures.
pub fn forget(layout: &Layout) -> Deletion {
    match list(layout) {
        Ok(sessions) => delete(sessions, |_| Ok(true)),
        Err(error) => Deletion {
            deleted: 0,
            errors: vec![(layout.captures_dir().into_std_path_buf(), error)],
        },
    }
}

/// Delete inactive sessions whose newest regular capture file is past retention.
/// A directory without regular files has no capture timestamp and is kept.
pub(crate) fn purge(sessions: Vec<PathBuf>, active: &HashSet<String>, now: SystemTime) -> Deletion {
    delete(sessions, |path| {
        if path
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .is_some_and(|name| active.contains(name))
        {
            return Ok(false);
        }

        let mut newest = None;
        for entry in fs::read_dir(path)? {
            let metadata = entry?.metadata()?;
            if metadata.is_file() {
                newest = newest.max(Some(metadata.modified()?));
            }
        }
        Ok(newest
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age > RETENTION))
    })
}

fn delete(sessions: Vec<PathBuf>, should_delete: impl Fn(&Path) -> io::Result<bool>) -> Deletion {
    let mut result = Deletion::default();
    for path in sessions {
        let removed = (|| {
            if !fs::symlink_metadata(&path)?.is_dir() || !should_delete(&path)? {
                return Ok(false);
            }
            fs::remove_dir_all(&path)?;
            Ok::<_, io::Error>(true)
        })();
        match removed {
            Ok(true) => result.deleted += 1,
            Ok(false) => {}
            Err(error)
                if error.kind() == io::ErrorKind::NotFound
                    && fs::symlink_metadata(&path)
                        .is_err_and(|e| e.kind() == io::ErrorKind::NotFound) => {}
            Err(error) => result.errors.push((path, error)),
        }
    }
    result
}

#[cfg(test)]
#[path = "../../tests/unit/store/captures.rs"]
mod tests;
