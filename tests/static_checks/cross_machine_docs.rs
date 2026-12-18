//! The documents that say how one person continues a feature on another
//! machine (ADR-0013), and the comments that used to call approvals
//! per-machine.

const GUIDE: &str = include_str!("../../docs/guides/planning-and-execution.md");
const ADR: &str = include_str!("../../docs/adr/0013-feature-snapshots-travel-on-a-hall-ref.md");
const ADR_0005: &str = include_str!("../../docs/adr/0005-local-working-documents.md");
const LAYOUT: &str = include_str!("../../docs/architecture/on-disk-layout.md");
const FEATURES_LAYOUT: &str = include_str!("../../src/store/layout/features.rs");
const APPROVE: &str = include_str!("../../src/action/plan/approve.rs");

#[test]
fn the_guide_says_how_to_continue_on_another_machine() {
    assert!(GUIDE.contains("\n## Continue on another machine\n"));
    for cited in [
        "`ivar feature push <feature>`",
        "`ivar feature pull <feature>`",
        "`ivar feature list --remote`",
        "`/ivar-save-feature-progress`",
    ] {
        assert!(GUIDE.contains(cited), "the guide does not cite {cited}");
    }
}

#[test]
fn adr_0013_supersedes_one_consequence_of_adr_0005() {
    assert!(ADR.starts_with("# ADR-0013 — Feature snapshots travel on a hall ref\n"));
    assert!(ADR.contains("- **Status:** accepted\n"));
    assert!(ADR.contains("`refs/ivar/features/<feature>`"));
    assert!(
        ADR_0005
            .contains("Superseded by [ADR-0013](0013-feature-snapshots-travel-on-a-hall-ref.md)"),
        "ADR-0005 must point its machine consequence at ADR-0013"
    );
}

#[test]
fn approvals_are_no_longer_called_per_machine() {
    assert!(LAYOUT.contains("remote.json"));
    assert!(LAYOUT.contains("refs/ivar/features/<name>"));
    assert!(!FEATURES_LAYOUT.contains("belong in no teammate's clone"));
    assert!(!APPROVE.contains("gitignored, per-machine"));
}
