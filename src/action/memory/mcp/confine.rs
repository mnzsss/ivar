use camino::{Utf8Path, Utf8PathBuf};

use crate::domain::memory_page::{DURABLE_ROOT, EPHEMERAL_ROOT, PERSONAL_ROOT, PageKind};
use crate::store::layout::Layout;

fn is_page_path(rel: &str) -> bool {
    let inside_roots = rel.starts_with(DURABLE_ROOT)
        || rel.starts_with(EPHEMERAL_ROOT)
        || rel.starts_with(PERSONAL_ROOT);
    let clean = !rel.contains('\\')
        && rel
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..");
    let kind = rel.split('/').nth(2).and_then(PageKind::parse);
    let known_kind = rel.starts_with(EPHEMERAL_ROOT)
        || if rel.starts_with(PERSONAL_ROOT) {
            kind == Some(PageKind::Preference)
        } else {
            kind.is_some()
        };
    inside_roots && clean && known_kind && rel.ends_with(".md")
}

pub(super) fn resolve_readable(layout: &Layout, rel: &str) -> Result<Utf8PathBuf, String> {
    if !is_page_path(rel) {
        return Err(format!(
            "`{rel}` is not a page path under docs/memory/<kind>/, .ivar/memory/ or .ivar/memory-local/preference/"
        ));
    }
    let path = layout.root().join(rel);
    refuse_symlinks(layout.root(), &path)?;
    Ok(path)
}

pub(super) struct Target {
    pub kind: PageKind,
    pub path: Utf8PathBuf,
    /// In `.ivar/memory-local/`: never committed, so a write there starts no sync.
    pub personal: bool,
}

pub(super) fn resolve_durable(layout: &Layout, rel: &str) -> Result<Target, String> {
    let parts: Vec<&str> = rel.split('/').collect();
    let named = |file: &str| {
        !rel.contains('\\')
            && file.len() > ".md".len()
            && file.ends_with(".md")
            && !file.starts_with('.')
    };
    let shaped = match parts.as_slice() {
        ["docs", "memory", kind, file] => PageKind::parse(kind)
            .filter(|kind| kind.is_durable())
            .filter(|_| named(file))
            .map(|kind| (kind, false)),
        [".ivar", "memory-local", "preference", file] if named(file) => {
            Some((PageKind::Preference, true))
        }
        _ => None,
    };
    let Some((kind, personal)) = shaped else {
        return Err(format!(
            "`{rel}` is not docs/memory/<durable kind>/<slug>.md or .ivar/memory-local/preference/<slug>.md"
        ));
    };
    let path = layout.root().join(rel);
    refuse_symlinks(layout.root(), &path)?;
    Ok(Target {
        kind,
        path,
        personal,
    })
}

pub(super) fn resolve_session(layout: &Layout, rel: &str) -> Result<Utf8PathBuf, String> {
    let parts: Vec<&str> = rel.split('/').collect();
    let shaped = matches!(parts.as_slice(), [".ivar", "memory", "session", file]
        if file.len() > ".md".len() && file.ends_with(".md") && !file.starts_with('.') && !rel.contains('\\'));
    if !shaped {
        return Err(format!("`{rel}` is not .ivar/memory/session/<id>.md"));
    }
    let path = layout.root().join(rel);
    refuse_symlinks(layout.root(), &path)?;
    Ok(path)
}

pub(super) fn refuse_symlinks(root: &Utf8Path, path: &Utf8Path) -> Result<(), String> {
    let mut current = root.to_path_buf();
    for component in path
        .strip_prefix(root)
        .map_err(|error| error.to_string())?
        .components()
    {
        current.push(component);
        if std::fs::symlink_metadata(&current).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(format!("`{current}` is a symlink"));
        }
    }
    Ok(())
}
