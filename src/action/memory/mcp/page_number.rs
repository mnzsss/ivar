//! The `NNN-` number of a page in a numbered kind, from the names in its
//! directory.

use crate::domain::memory_page::number_prefix;

/// The files `NNN-{slug}.md` among `names`, in number order.
pub(super) fn numbered_matches(names: &[String], slug: &str) -> Vec<String> {
    let tail = format!("{slug}.md");
    let mut files: Vec<(u32, &String)> = names
        .iter()
        .filter_map(|name| {
            let (number, rest) = number_prefix(name)?;
            (rest == tail).then_some((number, name))
        })
        .collect();
    files.sort();
    files.into_iter().map(|(_, name)| name.clone()).collect()
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_page_number.rs"]
mod tests;
