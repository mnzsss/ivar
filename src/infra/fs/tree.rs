//! Whole-tree helpers: a self-deleting temporary directory and a recursive copy.

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};

use super::{
    Error, SymlinkTarget, canonicalize, ensure_dir, not_utf8, read_symlink, remove_path, rename,
    stat,
};

/// The most disk space [`copy_dir_within`] may use.
pub(super) const COPY_LIMIT_MIB: u64 = 512;

/// The least disk space a file, a folder or a link counts for.
const MIN_SIZE: u64 = 4096;

/// A temporary directory created on disk that is recursively deleted on drop.
#[derive(Debug)]
pub struct TempDir {
    path: Utf8PathBuf,
}

impl TempDir {
    /// Create a new temporary directory under `std::env::temp_dir()`.
    /// # Errors
    ///
    /// Returns [`Error`] if the temp directory's path is not UTF-8 or it
    /// cannot be created.
    pub fn new() -> Result<Self, Error> {
        let id = uuid::Uuid::new_v4();
        let path_std = std::env::temp_dir().join(format!("ivar-tmp-{id}"));
        let path = Utf8PathBuf::from_path_buf(path_std).map_err(|p| Error::NotUtf8 {
            display: p.display().to_string(),
        })?;
        ensure_dir(&path)?;
        Ok(Self { path })
    }

    /// Create one under `parent`, for something that will be renamed into
    /// place beside it: a rename cannot cross filesystems.
    /// # Errors
    ///
    /// Returns [`Error`] if the directory cannot be created.
    pub fn new_in(parent: &Utf8Path) -> Result<Self, Error> {
        let path = parent.join(uuid::Uuid::new_v4().to_string());
        ensure_dir(&path)?;
        Ok(Self { path })
    }

    /// The path of the temporary directory.
    #[must_use]
    pub fn path(&self) -> &Utf8Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = remove_path(&self.path);
    }
}

/// Move the finished directory `staged` to `target` in one step.
///
/// `staged` is the caller's to drop afterwards. Someone reading `target`
/// meanwhile, or after an interruption, finds the old directory or the new
/// one, whole. When the system refuses to move between the two folders
/// (`EXDEV`), a copy beside `target` takes its place instead.
/// # Errors
///
/// Returns [`Error::Rename`] if the move fails, or what the copy returns;
/// `target` is unchanged then and nothing is left beside it.
pub fn swap_into_place(staged: &Utf8Path, target: &Utf8Path) -> Result<(), Error> {
    match swap_direct(staged, target) {
        Err(Error::Rename { source, .. })
            if source.kind() == std::io::ErrorKind::CrossesDevices =>
        {
            swap_by_copy(staged, target)
        }
        other => other,
    }
}

/// [`swap_into_place`] without the copy.
fn swap_direct(staged: &Utf8Path, target: &Utf8Path) -> Result<(), Error> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    use rustix::io::Errno;

    if let SymlinkTarget::Absent = read_symlink(target)? {
        if let Some(parent) = target.parent() {
            ensure_dir(parent)?;
        }
        return rename(staged, target);
    }
    match renameat_with(
        CWD,
        staged.as_std_path(),
        CWD,
        target.as_std_path(),
        RenameFlags::EXCHANGE,
    ) {
        Ok(()) => Ok(()),
        // Not every filesystem can exchange two names (NFS, exFAT).
        Err(Errno::INVAL | Errno::NOTSUP | Errno::NOSYS) => swap_by_renames(staged, target),
        Err(errno) => Err(Error::Rename {
            from: staged.to_owned(),
            to: target.to_owned(),
            source: errno.into(),
        }),
    }
}

/// Copy `staged` beside `target` and swap the copy in. The copy is a direct
/// swap, so a second `EXDEV` is an error and never a loop.
///
/// The name starts with a dot because `RepoName` refuses it: the folder is
/// never taken for a skill by whoever reads `target`'s folder meanwhile.
fn swap_by_copy(staged: &Utf8Path, target: &Utf8Path) -> Result<(), Error> {
    let parent = target.parent().unwrap_or_else(|| Utf8Path::new("."));
    ensure_dir(parent)?;
    // Dropped on every exit: it holds what was at `target`, or nothing.
    let aside = TempDir {
        path: parent.join(format!(".{}", uuid::Uuid::new_v4())),
    };
    copy_dir_within(staged, aside.path(), staged)?;
    swap_direct(aside.path(), target)
}

/// [`swap_into_place`] in three renames: an interruption between the first two
/// leaves `target` missing, and the old directory next to `staged`.
fn swap_by_renames(staged: &Utf8Path, target: &Utf8Path) -> Result<(), Error> {
    let aside = Utf8PathBuf::from(format!("{staged}.old"));
    rename(target, &aside)?;
    if let Err(error) = rename(staged, target) {
        rename(&aside, target)?;
        return Err(error);
    }
    rename(&aside, staged)
}

/// Recursively copy directory `src` to `dst`.
///
/// A link that leaves `src` is replaced by a copy of what it points at,
/// wherever that is. For content nobody vouches for, use [`copy_dir_within`].
/// # Errors
///
/// Returns [`Error`] if a directory entry cannot be read, a path is not
/// UTF-8, or a file/directory/symlink cannot be created or copied.
pub fn copy_dir(src: &Utf8Path, dst: &Utf8Path) -> Result<(), Error> {
    let mut space = Space {
        src,
        left: u64::MAX,
    };
    copy_tree(src, dst, None, &mut Vec::new(), &mut space)
}

/// [`copy_dir`] for a folder of a downloaded repository: nothing outside
/// `boundary` is read, nothing outside `dst` is written, and no link in `dst`
/// leaves `dst`.
///
/// A link is followed to its real place, whatever its text looks like. It
/// stays a link when its text leads to the same place in `dst`, and becomes a
/// copy of that place otherwise. A link that leads nowhere is left out: there
/// is nothing to copy, and it could reach something later.
///
/// The copy has a limit, because links can make a few small folders fill the
/// disk: in a chain where each holds two links to the next, every step doubles
/// the copy.
/// # Errors
///
/// Returns [`Error::EscapingLink`] naming the first link that leaves
/// `boundary`, [`Error::TooLarge`] past the limit, or what [`copy_dir`]
/// returns. `dst` may then hold part of the copy: pass a folder the caller
/// discards.
pub fn copy_dir_within(src: &Utf8Path, dst: &Utf8Path, boundary: &Utf8Path) -> Result<(), Error> {
    copy_within(src, dst, boundary, COPY_LIMIT_MIB * 1024 * 1024)
}

/// [`copy_dir_within`], using at most `limit` bytes.
fn copy_within(
    src: &Utf8Path,
    dst: &Utf8Path,
    boundary: &Utf8Path,
    limit: u64,
) -> Result<(), Error> {
    let boundary = canonicalize(boundary)?;
    let real_src = canonicalize(src)?;
    if !real_src.starts_with(&boundary) {
        return Err(Error::EscapingLink {
            path: src.to_owned(),
        });
    }
    let mut space = Space { src, left: limit };
    copy_tree(&real_src, dst, Some(&boundary), &mut Vec::new(), &mut space)?;
    // `copy_link` keeps no link that leaves `dst`. Check the result as well, in
    // case it is ever wrong about one.
    links_stay_inside(dst)
}

/// The disk space a copy may still use.
struct Space<'a> {
    /// The folder being copied, to name it when it is too large.
    src: &'a Utf8Path,
    left: u64,
}

impl Space<'_> {
    fn take(&mut self, bytes: u64) -> Result<(), Error> {
        let Some(left) = self.left.checked_sub(bytes) else {
            return Err(Error::TooLarge {
                path: self.src.to_owned(),
            });
        };
        self.left = left;
        Ok(())
    }
}

/// `sources` are the real paths of the folders being copied right now, so a
/// link back into one of them is refused instead of followed forever.
///
/// With a `boundary`, `src` must be a real path inside it.
fn copy_tree(
    src: &Utf8Path,
    dst: &Utf8Path,
    boundary: Option<&Utf8Path>,
    sources: &mut Vec<std::path::PathBuf>,
    space: &mut Space<'_>,
) -> Result<(), Error> {
    let real_src = real_path(src.as_std_path())?;
    if sources.iter().any(|open| open.starts_with(&real_src)) {
        return Err(Error::Read {
            path: src.to_owned(),
            source: std::io::Error::other("symlinks form a loop"),
        });
    }
    sources.push(real_src);
    ensure_dir(dst)?;
    for entry in walkdir::WalkDir::new(src.as_std_path()) {
        let entry = entry.map_err(|e| Error::Read {
            path: src.to_owned(),
            source: e.into(),
        })?;
        let rel_path = entry
            .path()
            .strip_prefix(src.as_std_path())
            .map_err(|_| Error::Read {
                path: src.to_owned(),
                source: std::io::Error::other("strip_prefix failed"),
            })?;
        if rel_path.as_os_str().is_empty() {
            continue;
        }
        space.take(MIN_SIZE)?;
        let rel_utf8 = Utf8Path::from_path(rel_path).ok_or_else(|| not_utf8(entry.path()))?;
        let path = src.join(rel_utf8);
        let target_path = dst.join(rel_utf8);
        // On a disk that takes `a` and `A` for one name, a link may already be
        // here, and writing to it would write wherever it leads.
        if boundary.is_some() && matches!(read_symlink(&target_path)?, SymlinkTarget::Target(_)) {
            return Err(Error::Write {
                path: target_path,
                source: std::io::ErrorKind::AlreadyExists.into(),
            });
        }

        let file_type = entry.file_type();
        if file_type.is_dir() {
            ensure_dir(&target_path)?;
        } else if file_type.is_file() {
            if let Some(parent) = target_path.parent() {
                ensure_dir(parent)?;
            }
            copy_file(&path, &target_path, space)?;
        } else if file_type.is_symlink() {
            if let Some(parent) = target_path.parent() {
                ensure_dir(parent)?;
            }
            copy_link(&path, &target_path, src, boundary, sources, space)?;
        }
    }
    sources.pop();
    Ok(())
}

/// Copy `link`, found in `src`, to `dst`: as a link when its text means the
/// same place in the copy of `src`, otherwise as a copy of what it leads to.
///
/// Without a `boundary`, a link leads where its text says. With one, it leads
/// to its real path, and that is the path that is checked and then copied.
fn copy_link(
    link: &Utf8Path,
    dst: &Utf8Path,
    src: &Utf8Path,
    boundary: Option<&Utf8Path>,
    sources: &mut Vec<std::path::PathBuf>,
    space: &mut Space<'_>,
) -> Result<(), Error> {
    let text = fs_err::read_link(link.as_std_path()).map_err(|source| Error::Read {
        path: link.to_owned(),
        source,
    })?;
    let text = Utf8PathBuf::from_path_buf(text).map_err(|text| not_utf8(&text))?;
    let folder = link.parent().unwrap_or(src);
    let src = lexically_normalise(src);

    let (target, keep) = if let Some(boundary) = boundary {
        let real = match canonicalize(link) {
            Ok(real) if real.starts_with(boundary) => real,
            Ok(_) => {
                return Err(Error::EscapingLink {
                    path: link.to_owned(),
                });
            }
            // It leads nowhere.
            Err(Error::Read { .. }) => return Ok(()),
            Err(error) => return Err(error),
        };
        let keep = leads_straight_to(&real, &text, folder, &src);
        (real, keep)
    } else {
        let target = lexically_normalise(&folder.join(&text));
        let keep = text.is_relative() && target.starts_with(&src);
        (target, keep)
    };

    if keep {
        super::create_symlink(&text, dst)
    } else if src.starts_with(&target) {
        Err(Error::Read {
            path: link.to_owned(),
            source: std::io::Error::other("symlink points at an ancestor of the copied tree"),
        })
    } else if target.is_dir() {
        copy_tree(&target, dst, boundary, sources, space)
    } else if target.is_file() {
        copy_file(&target, dst, space)
    } else {
        Ok(())
    }
}

/// Whether the `text` of a link in `folder` leads to `real` by itself: up
/// without leaving `src`, then down without going through another link.
///
/// Only then does it mean the same place in a copy of `src`, where a linked
/// folder may have become a copy. `folder`, `src` and `real` are real paths.
fn leads_straight_to(real: &Utf8Path, text: &Utf8Path, folder: &Utf8Path, src: &Utf8Path) -> bool {
    // A `./` at the start changes nothing.
    let mut text = text.strip_prefix(".").unwrap_or(text);
    let mut folder = folder;
    while let (Ok(rest), Some(parent)) = (text.strip_prefix(".."), folder.parent()) {
        (folder, text) = (parent, rest);
    }
    text.is_relative() && folder.starts_with(src) && folder.join(text) == real
}

/// The first [`MIN_SIZE`] bytes are already taken from `space`, as for a folder
/// or a link.
fn copy_file(from: &Utf8Path, to: &Utf8Path, space: &mut Space<'_>) -> Result<(), Error> {
    let size = stat(from)?.map_or(0, |meta| meta.len());
    space.take(size.saturating_sub(MIN_SIZE))?;
    fs_err::copy(from.as_std_path(), to.as_std_path()).map_err(|source| Error::Write {
        path: to.to_owned(),
        source,
    })?;
    Ok(())
}

/// Check that every link in `dir` leads to something in `dir`.
///
/// # Errors
///
/// Returns [`Error::EscapingLink`] naming the first link that does not, or
/// [`Error::Read`] if `dir` cannot be read.
pub fn links_stay_inside(dir: &Utf8Path) -> Result<(), Error> {
    let root = real_path(dir.as_std_path())?;
    for entry in walkdir::WalkDir::new(dir.as_std_path()) {
        let entry = entry.map_err(|e| Error::Read {
            path: dir.to_owned(),
            source: e.into(),
        })?;
        if entry.file_type().is_symlink()
            && !fs_err::canonicalize(entry.path()).is_ok_and(|real| real.starts_with(&root))
        {
            return Err(Error::EscapingLink {
                path: Utf8PathBuf::from_path_buf(entry.path().to_path_buf()).unwrap_or_default(),
            });
        }
    }
    Ok(())
}

/// [`canonicalize`] for a path that need not be UTF-8.
fn real_path(path: &std::path::Path) -> Result<std::path::PathBuf, Error> {
    fs_err::canonicalize(path).map_err(|source| Error::Read {
        path: Utf8PathBuf::from_path_buf(path.to_path_buf()).unwrap_or_default(),
        source,
    })
}

fn lexically_normalise(path: &Utf8Path) -> Utf8PathBuf {
    let mut normalised = Utf8PathBuf::new();
    for component in path.components() {
        match component {
            Utf8Component::CurDir => {}
            Utf8Component::ParentDir => {
                normalised.pop();
            }
            other => normalised.push(other),
        }
    }
    normalised
}

#[cfg(test)]
#[path = "../../../tests/unit/infra/fs/tree.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../tests/unit/infra/fs/swap.rs"]
mod swap_tests;
