use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, de};

use crate::domain::memory_page::{
    MAX_SHARED_PAGE_BYTES, Page, PageIssue, PageMeta, ParsedFrontmatter, build_page,
    is_preference_path,
};
use crate::infra::frontmatter;

const KNOWN_KEYS: [&str; 6] = ["title", "kind", "tags", "pinned", "relations", "expires_at"];

const PREFERENCE_KEYS: [&str; 2] = ["repos", "required"];

#[derive(Deserialize)]
struct PreferenceFields {
    #[serde(default)]
    repos: Vec<String>,
    #[serde(default, deserialize_with = "literal_bool")]
    required: bool,
}

fn literal_bool<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    serde_json::Value::deserialize(deserializer)?
        .as_bool()
        .ok_or_else(|| de::Error::custom("`required` must be true or false"))
}

fn parse_meta(rel_path: &str, source: &str, block: &str) -> Result<PageMeta, String> {
    let mut meta = frontmatter::parse::<PageMeta>(source).map_err(|error| error.to_string())?;
    if is_preference_path(rel_path) {
        // Disable YAML 1.1 boolean aliases and scalar-to-string coercion for
        // preference fields. Other page metadata keeps its existing parser.
        let mut options = serde_saphyr::Options::default();
        options.strict_booleans = true;
        options.no_schema = true;
        let fields: PreferenceFields = serde_saphyr::from_str_with_options(block, options)
            .map_err(|error| error.to_string())?;
        meta.repos = fields.repos;
        meta.required = fields.required;
    }
    Ok(meta)
}

fn unknown_keys(rel_path: &str, source: &str) -> Vec<String> {
    let preference = is_preference_path(rel_path);
    frontmatter::parse::<BTreeMap<String, serde::de::IgnoredAny>>(source)
        .map(|keys| {
            keys.into_keys()
                .filter(|key| {
                    let key = key.as_str();
                    !(KNOWN_KEYS.contains(&key) || preference && PREFERENCE_KEYS.contains(&key))
                })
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
            let front = match parse_meta(rel_path, source, split.frontmatter.unwrap_or_default()) {
                Ok(meta) => Ok(ParsedFrontmatter {
                    meta,
                    unknown_fields: unknown_keys(rel_path, source),
                }),
                Err(err) => Err(err),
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
    let text = String::from_utf8(read_shared_bytes(root, rel)?).ok()?;
    let page = parse_page(rel, &text).ok()?;
    if let Some(expiry) = page.meta.expires_at {
        let now = crate::domain::session::rfc3339_now();
        if expiry.get(..19)? <= now.get(..19)? {
            return None;
        }
    }
    Some(text)
}

pub(crate) fn read_shared_bytes(root: &camino::Utf8Path, rel: &str) -> Option<Vec<u8>> {
    let (file, _) = open_page(root, rel)?;
    read_page_bytes(&file)
}

/// Open a bounded regular page without following links in its path.
pub(crate) fn open_page(
    root: &camino::Utf8Path,
    rel: &str,
) -> Option<(std::fs::File, std::fs::Metadata)> {
    use rustix::fs::{self as at, Mode, OFlags};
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
    let file = std::fs::File::from(fd);
    let meta = file.metadata().ok()?;
    (meta.is_file() && meta.len() <= MAX_SHARED_PAGE_BYTES).then_some((file, meta))
}

/// Also bound the read in case the page grows after it is opened.
pub(crate) fn read_page_bytes(file: &std::fs::File) -> Option<Vec<u8>> {
    use std::io::Read;

    let mut bytes = Vec::new();
    file.take(MAX_SHARED_PAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_SHARED_PAGE_BYTES).then_some(bytes)
}
