#![allow(clippy::unwrap_used, clippy::indexing_slicing)]
use super::*;
use crate::action::context::suggest::Candidate;
use crate::domain::context::TokenRange;
use crate::domain::name::FeatureName;

#[test]
fn task_memory_exact_fit_and_unknown_reservation() {
    let candidate = |id: &str, required: bool, tokens: Option<u64>| {
        let mut item = Candidate::new(
            id.into(),
            id.into(),
            "hall".into(),
            "original".into(),
            required,
            None,
        );
        item.tokens = tokens.map(|max| TokenRange { min: max, max });
        item
    };
    let mut excluded = candidate("memory:decision/excluded", false, Some(3));
    excluded.status = "excluded";
    let mut report = SuggestReport {
        feature: FeatureName::new("test").unwrap(),
        task: "task.md".into(),
        candidates: vec![
            candidate("policy:a", true, Some(3)),
            excluded,
            candidate("memory:decision/a", false, Some(3)),
            candidate("memory:decision/b", false, Some(3)),
        ],
        notes: vec![],
        budget_tokens: Some(6),
        required_tokens: TokenRange::ZERO,
        required_excess_tokens: None,
    };
    allocate(&mut report);
    assert_eq!(
        report
            .candidates
            .iter()
            .map(|c| c.status)
            .collect::<Vec<_>>(),
        vec!["included", "excluded", "included", "excluded"]
    );
    report.candidates[0].tokens = None;
    report.candidates[2].status = "included";
    report.candidates[3].status = "included";
    allocate(&mut report);
    assert_eq!(report.candidates[2].status, "excluded");
    assert_eq!(report.candidates[3].status, "excluded");
    assert_eq!(report.candidates[1].reasons.len(), 1);
    assert!(report.notes.iter().any(|n| n.status == "advisory"));
}

#[test]
fn task_memory_references_skip_fences_and_reprocess_fields() {
    assert_eq!(
        references(
            "**Memory refs:** `docs/memory/decision/a.md`, none\n- `docs/memory/decision/b.md`\n**Memory refs:** docs/memory/decision/c.md\n```\n**Memory refs:** secret\n```"
        ),
        vec![
            "docs/memory/decision/a.md",
            "docs/memory/decision/b.md",
            "docs/memory/decision/c.md"
        ]
    );
}
