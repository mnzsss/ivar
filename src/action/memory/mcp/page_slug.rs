//! The slug a page is filed under.

use crate::domain::memory_page::{PageKind, has_number_prefix, is_kebab};

pub(super) fn kebab(title: &str) -> String {
    title
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

pub(super) fn validate_slug(slug: &str, kind: PageKind) -> Result<(), String> {
    if !is_kebab(slug) {
        return Err(format!("`{slug}` is not a kebab-case ASCII slug"));
    }
    if kind.numbered() && has_number_prefix(slug) {
        return Err("`slug` must not carry the NNN- prefix; the tool assigns it".to_owned());
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_page_slug.rs"]
mod tests;
