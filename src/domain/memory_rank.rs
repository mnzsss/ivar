//! Reciprocal-rank fusion constants and the FTS5 boundary for user text.

use super::memory_page::Tier;

pub const RRF_K: f64 = 60.0;
pub const NEIGHBOUR_SEEDS: usize = 10;
/// How many FTS candidates fusion takes from the durable pages, and again from the `session` ones.
pub const CANDIDATES: usize = 50;
/// Rank where link neighbours start: past every rank of either group's FTS candidates, so they trail the FTS hits.
pub const LINK_TAIL_START: usize = CANDIDATES;
pub const PINNED_BONUS: f64 = 1.1;
pub const FOLLOW_UPS_TAG: &str = "follow-ups";
/// Demotes review follow-up pages unless the query or a tag filter asks for them.
pub const FOLLOW_UPS_PRIOR: f64 = 0.82;

/// Whether normalised query terms name follow-ups, as one term or as the adjacent pair
/// `follow`, `ups`. A bare `follow` does not count.
#[must_use]
pub fn query_names_follow_ups(terms: &[String]) -> bool {
    terms.iter().any(|term| {
        matches!(
            term.as_str(),
            "follow-ups" | "follow-up" | "followups" | "followup"
        )
    }) || terms
        .windows(2)
        .any(|pair| matches!(pair, [first, second] if first == "follow" && matches!(second.as_str(), "ups" | "up")))
}

/// Weight used only to break ties between equal fused scores; it is not a score factor.
#[must_use]
pub const fn tier_tie_break_weight(tier: Tier) -> f64 {
    match tier {
        Tier::Semantic => 1.05,
        Tier::Procedural => 1.0,
        Tier::Episodic | Tier::Working => 0.9,
    }
}

#[must_use]
#[allow(clippy::cast_precision_loss)]
pub fn rrf_contribution(rank: usize) -> f64 {
    1.0 / (RRF_K + rank as f64 + 1.0)
}

/// Whether `text` holds no words to search for: nothing but whitespace, `*` and quotes.
#[must_use]
pub fn asks_for_everything(text: &str) -> bool {
    text.chars()
        .all(|c| c.is_whitespace() || matches!(c, '*' | '"'))
}

/// Every token is quoted, so no input reaches the FTS5 parser as syntax.
#[must_use]
pub fn fts_expression(text: &str) -> Option<String> {
    let terms: Vec<String> = text
        .split_whitespace()
        .map(|term| term.replace('"', ""))
        .filter(|term| !term.is_empty())
        .map(|term| format!("\"{term}\""))
        .collect();
    (!terms.is_empty()).then(|| terms.join(" OR "))
}

#[cfg(test)]
#[path = "../../tests/unit/domain/memory_rank.rs"]
mod tests;
