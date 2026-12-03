//! The `NNN-` number of a page in a numbered kind, from the names in its
//! directory.

/// The files `NNN-{slug}.md` among `names`, in number order.
pub(super) fn numbered_matches(names: &[String], slug: &str) -> Vec<String> {
    let tail = format!("{slug}.md");
    let mut files: Vec<String> = names
        .iter()
        .filter_map(|name| {
            let (digits, rest) = name.split_once('-')?;
            (digits.len() == 3 && digits.bytes().all(|b| b.is_ascii_digit()) && rest == tail)
                .then(|| name.clone())
        })
        .collect();
    files.sort();
    files
}

/// One past the highest three-digit `NNN-` prefix among `names`, whatever
/// their extension; 1 when there is none.
pub(super) fn next_page_number(names: &[String]) -> u32 {
    let highest = names
        .iter()
        .filter_map(|name| {
            let (digits, _) = name.split_once('-')?;
            if digits.len() == 3 {
                digits.parse::<u32>().ok()
            } else {
                None
            }
        })
        .max()
        .unwrap_or(0);
    highest + 1
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_page_number.rs"]
mod tests;
