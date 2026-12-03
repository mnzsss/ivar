//! Test trees built once per process and copied into each test.
//!
//! A hall a test builds through the real actions costs tens of milliseconds
//! of `git` and file writes. [`copied`] builds it the first time a key is
//! asked for, keeps it as a template, and hands every test a copy in a fresh
//! temp dir. The template's temp dir path is written into the tree (worktree
//! `gitdir` files, origin URLs, the manifest, state files), so the copy
//! replaces it byte for byte with its own: both are `tempfile` dirs of the
//! same length, so binary files such as SQLite databases keep their layout.
//! The templates' temp dirs live until the process ends.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};

use camino::{Utf8Path, Utf8PathBuf};
use tempfile::TempDir;

use super::shared::hall_root;

struct Template {
    _dir: TempDir,
    root: Utf8PathBuf,
}

/// One slot per key. The map's lock is held only to find the slot, so a
/// `build` may itself ask for the template of another key.
static TEMPLATES: LazyLock<Mutex<HashMap<String, Arc<OnceLock<Template>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// A copy of the hall `build` makes for `key`, as `hall_root` lays it out:
/// the guard of a fresh temp dir and its `hall` subdirectory. `build` runs
/// once per key per process; it must leave everything it writes inside its
/// temp dir.
pub(crate) fn copied(
    key: &str,
    build: impl FnOnce() -> (TempDir, Utf8PathBuf),
) -> (TempDir, Utf8PathBuf) {
    let slot = Arc::clone(
        TEMPLATES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(key.to_owned())
            .or_default(),
    );
    let template = &slot
        .get_or_init(|| {
            let (dir, root) = build();
            Template { _dir: dir, root }
        })
        .root;
    let (guard, root) = hall_root();
    let from = template.parent().unwrap();
    let to = root.parent().unwrap();
    assert_eq!(
        from.as_str().len(),
        to.as_str().len(),
        "a template only copies into a temp dir of its own length"
    );
    copy_tree(from, to, from.as_str().as_bytes(), to.as_str().as_bytes());
    (guard, root)
}

fn copy_tree(from: &Utf8Path, to: &Utf8Path, old: &[u8], new: &[u8]) {
    std::fs::create_dir_all(to).unwrap();
    for entry in from.read_dir_utf8().unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            copy_tree(entry.path(), &target, old, new);
            // After its entries: a read-only directory takes no new files.
            let permissions = std::fs::metadata(entry.path()).unwrap().permissions();
            std::fs::set_permissions(&target, permissions).unwrap();
        } else if kind.is_symlink() {
            let link = std::fs::read_link(entry.path()).unwrap();
            let link = replaced(link.as_os_str().as_encoded_bytes(), old, new);
            #[cfg(unix)]
            std::os::unix::fs::symlink(
                <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&link),
                &target,
            )
            .unwrap();
        } else {
            let bytes = std::fs::read(entry.path()).unwrap();
            std::fs::write(&target, replaced(&bytes, old, new)).unwrap();
            let permissions = std::fs::metadata(entry.path()).unwrap().permissions();
            std::fs::set_permissions(&target, permissions).unwrap();
        }
    }
}

/// `bytes` with every `old` replaced by `new`, which has the same length.
fn replaced(bytes: &[u8], old: &[u8], new: &[u8]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let mut at = 0;
    while let Some(found) = out
        .get(at..)
        .and_then(|rest| rest.windows(old.len()).position(|window| window == old))
    {
        let start = at + found;
        out.get_mut(start..start + new.len())
            .unwrap()
            .copy_from_slice(new);
        at = start + new.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template_root(key: &str) -> Utf8PathBuf {
        let slot = Arc::clone(TEMPLATES.lock().unwrap().get(key).unwrap());
        slot.get().unwrap().root.clone()
    }

    mod replaced {
        use super::replaced;

        #[test]
        fn no_occurrence() {
            assert_eq!(replaced(b"abc", b"xy", b"zw"), b"abc");
        }

        #[test]
        fn one_occurrence() {
            assert_eq!(replaced(b"a/xy/b", b"xy", b"zw"), b"a/zw/b");
        }

        #[test]
        fn two_occurrences_side_by_side() {
            assert_eq!(replaced(b"xyxy", b"xy", b"zw"), b"zwzw");
        }

        #[test]
        fn an_occurrence_at_the_end() {
            assert_eq!(replaced(b"abxy", b"xy", b"zw"), b"abzw");
        }

        #[test]
        fn empty_bytes() {
            assert_eq!(replaced(b"", b"xy", b"zw"), b"");
        }
    }

    fn files_naming(dir: &Utf8Path, needle: &str) -> Vec<Utf8PathBuf> {
        let mut found = Vec::new();
        for entry in dir.read_dir_utf8().unwrap() {
            let entry = entry.unwrap();
            let kind = entry.file_type().unwrap();
            if kind.is_dir() {
                found.extend(files_naming(entry.path(), needle));
            } else if kind.is_symlink() {
                let link = std::fs::read_link(entry.path()).unwrap();
                if link.to_string_lossy().contains(needle) {
                    found.push(entry.path().to_path_buf());
                }
            } else if std::fs::read(entry.path())
                .unwrap()
                .windows(needle.len())
                .any(|window| window == needle.as_bytes())
            {
                found.push(entry.path().to_path_buf());
            }
        }
        found
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_directory_stays_read_only() {
        use std::os::unix::fs::PermissionsExt;
        let build = || {
            let (dir, root) = hall_root();
            std::fs::create_dir(root.join("locked")).unwrap();
            std::fs::write(root.join("locked/file"), "x").unwrap();
            std::fs::set_permissions(root.join("locked"), std::fs::Permissions::from_mode(0o555))
                .unwrap();
            (dir, root)
        };

        let (_guard, root) = copied("read-only-test", build);

        let mode = std::fs::metadata(root.join("locked"))
            .unwrap()
            .permissions()
            .mode();
        for locked in [root.clone(), template_root("read-only-test")] {
            std::fs::set_permissions(
                locked.join("locked"),
                std::fs::Permissions::from_mode(0o755),
            )
            .unwrap();
        }
        assert_eq!(mode & 0o777, 0o555);
    }

    #[test]
    fn a_template_can_be_built_from_the_copy_of_another() {
        let (_inner_guard, inner) = copied("template-inner", || {
            let (dir, root) = hall_root();
            std::fs::write(root.join("inner.txt"), "inner").unwrap();
            (dir, root)
        });
        drop(inner);

        let (_guard, root) = copied("template-outer", || {
            copied("template-inner", || unreachable!())
        });

        assert_eq!(
            std::fs::read_to_string(root.join("inner.txt")).unwrap(),
            "inner"
        );
    }

    #[test]
    fn a_copy_names_its_own_dir_and_never_the_template() {
        let build = || {
            let (dir, root) = hall_root();
            std::fs::write(root.join("self.txt"), root.as_str()).unwrap();
            #[cfg(unix)]
            std::os::unix::fs::symlink(root.join("self.txt"), root.join("link")).unwrap();
            (dir, root)
        };
        let (_template_guard, template) = copied("template-test", build);
        let template_root = template_root("template-test");

        let (_guard, root) = copied("template-test", || unreachable!());

        assert_eq!(
            files_naming(
                root.parent().unwrap(),
                template_root.parent().unwrap().as_str()
            ),
            Vec::<Utf8PathBuf>::new()
        );
        assert_eq!(
            std::fs::read_to_string(root.join("self.txt")).unwrap(),
            root
        );
        assert_ne!(root, template);
    }
}
