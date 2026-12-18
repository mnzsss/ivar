use std::collections::BTreeMap;

use crate::domain::memory_page::{Page, PageIssue, PageMeta, ParsedFrontmatter, build_page};
use crate::infra::frontmatter;

const MAX_SHARED_PAGE_BYTES: u64 = 1024 * 1024;

const KNOWN_KEYS: [&str; 6] = ["title", "kind", "tags", "pinned", "relations", "expires_at"];

fn unknown_keys(source: &str) -> Vec<String> {
    frontmatter::parse::<BTreeMap<String, serde::de::IgnoredAny>>(source)
        .map(|keys| {
            keys.into_keys()
                .filter(|key| !KNOWN_KEYS.contains(&key.as_str()))
                .collect()
        })
        .unwrap_or_default()
}

/// # Errors
///
/// Returns the issues that make the page unreadable.
pub fn parse_page(rel_path: &str, source: &str) -> Result<Page, Vec<PageIssue>> {
    let split_res = frontmatter::split(source);
    let (body, front_res) = match split_res {
        Ok(split) => {
            let body = split.body;
            let front = match frontmatter::parse::<PageMeta>(source) {
                Ok(meta) => Ok(ParsedFrontmatter {
                    meta,
                    unknown_fields: unknown_keys(source),
                }),
                Err(err) => Err(err.to_string()),
            };
            (body, front)
        }
        Err(err) => (source, Err(err.to_string())),
    };

    build_page(rel_path, front_res, body)
}

pub fn validate_page(rel_path: &str, source: &str) -> Vec<PageIssue> {
    match parse_page(rel_path, source) {
        Ok(page) => page.warnings(),
        Err(issues) => issues,
    }
}

#[cfg(test)]
#[path = "../../../tests/unit/store/memory/page_source.rs"]
mod tests;

/// Read a shared page without following links in any path component.
pub(crate) fn read_shared(root: &camino::Utf8Path, rel: &str) -> Option<String> {
    use rustix::fs::{self as at, FileType, Mode, OFlags};
    use std::io::Read;
    use std::path::Component;
    let parts: Vec<_> = std::path::Path::new(rel).components().collect();
    if parts.is_empty()
        || !parts
            .iter()
            .all(|part| matches!(part, Component::Normal(_)))
        || rel
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
    {
        return None;
    }
    let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::DIRECTORY;
    let mut roots = root.as_std_path().components();
    let first = roots
        .next()
        .map_or(std::ffi::OsStr::new("."), |p| p.as_os_str());
    let mut dir = at::open(first, flags, Mode::empty()).ok()?;
    for part in roots {
        dir = at::openat(&dir, part.as_os_str(), flags, Mode::empty()).ok()?;
    }
    for part in parts.iter().take(parts.len().saturating_sub(1)) {
        dir = at::openat(&dir, part.as_os_str(), flags, Mode::empty()).ok()?;
    }
    let fd = at::openat(
        &dir,
        parts.last()?.as_os_str(),
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .ok()?;
    let stat = at::fstat(&fd).ok()?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile
        || u64::try_from(stat.st_size).map_or(true, |size| size > MAX_SHARED_PAGE_BYTES)
    {
        return None;
    }
    let mut text = String::new();
    std::fs::File::from(fd)
        .take(MAX_SHARED_PAGE_BYTES + 1)
        .read_to_string(&mut text)
        .ok()?;
    if text.len() as u64 > MAX_SHARED_PAGE_BYTES {
        return None;
    }
    let page = parse_page(rel, &text).ok()?;
    if let Some(expiry) = page.meta.expires_at {
        let now = crate::domain::session::rfc3339_now();
        if expiry.get(..19)? <= now.get(..19)? {
            return None;
        }
    }
    Some(text)
}
