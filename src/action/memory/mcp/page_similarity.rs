//! How alike two page titles are.

use std::collections::BTreeSet;

pub(super) fn words(title: &str) -> BTreeSet<String> {
    title
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_owned)
        .collect()
}

pub(super) fn overlap(a: &BTreeSet<String>, b: &BTreeSet<String>) -> f64 {
    let either = a.union(b).count();
    if either == 0 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    let ratio = a.intersection(b).count() as f64 / either as f64;
    ratio
}

#[cfg(test)]
#[path = "../../../../tests/unit/action/memory/mcp_page_similarity.rs"]
mod tests;
