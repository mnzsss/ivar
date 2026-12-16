//! Test temp dirs that outlive their test process.
//!
//! `ivar` makes `.ivar/repos/<repo>/main` read-only, so `TempDir`'s removal of
//! a test hall fails silently, and the dirs that hall templates and the test
//! `HOME` live in sit in statics that are never dropped. Each test process
//! lists the temp dirs it makes in a file named by its pid; the first helper
//! call of a later process removes what an exited process left behind.

use std::io::Write as _;
use std::path::{Path, PathBuf};

fn registry() -> PathBuf {
    std::env::temp_dir().join("ivar-test-dirs")
}

/// Lists `dir` for removal once this process has exited.
pub(crate) fn register(dir: &Path) {
    static SWEEP: std::sync::Once = std::sync::Once::new();
    let registry = registry();
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    let _ = builder.create(&registry);
    let Some(dir) = dir.to_str() else { return };
    let Ok(mut list) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(registry.join(std::process::id().to_string()))
    else {
        return;
    };
    if !owned_like(&registry, &list) {
        return;
    }
    SWEEP.call_once(|| sweep(&registry));
    // One `write` per line: `O_APPEND` keeps it whole across parallel tests.
    let _ = list.write_all(format!("{dir}\n").as_bytes());
}

/// Whether `registry` belongs to the user who owns `list`, a file this process
/// just made: a registry another user planted is never trusted.
fn owned_like(registry: &Path, list: &std::fs::File) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        let (Ok(dir), Ok(file)) = (std::fs::symlink_metadata(registry), list.metadata()) else {
            return false;
        };
        dir.is_dir() && dir.uid() == file.uid()
    }
    #[cfg(not(unix))]
    {
        let _ = (registry, list);
        true
    }
}

/// Removes the dirs listed by every process in `registry` that is gone. Only a
/// `.tmp*` dir directly in the temp dir is removed, whatever a list says.
pub(crate) fn sweep(registry: &Path) {
    let temp = std::env::temp_dir();
    for entry in std::fs::read_dir(registry).into_iter().flatten().flatten() {
        let list = entry.path();
        if !owner_is_gone(&list, &entry.file_name().to_string_lossy()) {
            continue;
        }
        for dir in std::fs::read_to_string(&list).unwrap_or_default().lines() {
            let dir = Path::new(dir);
            let is_test_dir = dir.parent() == Some(temp.as_path())
                && dir
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(".tmp"));
            if is_test_dir && dir.exists() {
                make_writable(dir);
                let _ = std::fs::remove_dir_all(dir);
            }
        }
        let _ = std::fs::remove_file(&list);
    }
}

/// Linux asks `/proc`, other unixes `kill -0`; elsewhere a list untouched for
/// a day counts as gone.
// ponytail: a reused pid spares its dirs until a later run; harmless.
fn owner_is_gone(list: &Path, pid: &str) -> bool {
    if pid.parse::<u32>().is_err() {
        return false;
    }
    if cfg!(target_os = "linux") {
        return !Path::new("/proc").join(pid).exists();
    }
    if cfg!(unix) {
        return std::process::Command::new("kill")
            .args(["-0", pid])
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| !s.success());
    }
    std::fs::metadata(list)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|age| age.as_secs() > 24 * 60 * 60))
}

/// Gives `dir` and every directory under it `u+w`, never following a link.
fn make_writable(dir: &Path) {
    let Ok(meta) = std::fs::symlink_metadata(dir) else {
        return;
    };
    if !meta.is_dir() {
        return;
    }
    let mut perms = meta.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        perms.set_mode(perms.mode() | 0o700);
    }
    #[cfg(not(unix))]
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    let _ = std::fs::set_permissions(dir, perms);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        make_writable(&entry.path());
    }
}
