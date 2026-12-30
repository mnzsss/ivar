//! The documents that say how a feature is planned in Linear (ADR-0021), and
//! every list of what the binary does on the network or carries in a snapshot.

const GUIDE: &str = include_str!("../../docs/guides/linear.md");
const ADR: &str =
    include_str!("../../docs/adr/0021-linear-holds-the-text-ivar-holds-the-approval.md");
const ADR_0013: &str =
    include_str!("../../docs/adr/0013-feature-snapshots-travel-on-a-hall-ref.md");
const LIMITATIONS: &str = include_str!("../../docs/reference/limitations.md");
const ON_DISK: &str = include_str!("../../docs/reference/on-disk-format.md");
const INDEX: &str = include_str!("../../docs/README.md");
const PLANNING: &str = include_str!("../../docs/guides/planning-and-execution.md");
const README: &str = include_str!("../../README.md");
const SECURITY: &str = include_str!("../../SECURITY.md");
const READ: &str = include_str!("../../src/action/linear/read.rs");

/// Markdown wraps where it wants, so a sentence is compared with one space
/// between words.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn the_guide_names_every_reason_linear_was_not_read() {
    for code in [
        "linear.no_server",
        "linear.not_signed_in",
        "linear.unreachable",
        "linear.unreadable",
        "linear.issue_not_found",
    ] {
        assert!(READ.contains(&format!("\"{code}\"")), "{code} is gone");
        assert!(
            GUIDE.contains(&format!("| `{code}` |")),
            "the guide does not explain {code}"
        );
    }
}

#[test]
fn both_network_lists_name_the_linear_read() {
    assert!(
        one_line(README)
            .contains("reading the Linear issue of a feature created with `--issue`, through")
    );
    assert!(
        one_line(SECURITY)
            .contains("and reading the Linear issue of a feature created with `--issue`")
    );
}

#[test]
fn every_snapshot_list_carries_the_link() {
    assert!(ON_DISK.contains("`planning/linear.json`"));
    assert!(ADR_0013.contains("`planning/linear.json`"));
    assert!(PLANNING.contains("`planning/{approvals,linear}.json`"));
}

#[test]
fn the_guide_is_reachable_and_the_adrs_point_at_each_other() {
    assert!(INDEX.contains("(guides/linear.md)"));
    assert!(PLANNING.contains("(linear.md)"));
    assert!(LIMITATIONS.contains("\n## Planning in Linear\n"));
    assert!(ADR.contains("(0013-feature-snapshots-travel-on-a-hall-ref.md)"));
    assert!(
        ADR_0013.contains("(0021-linear-holds-the-text-ivar-holds-the-approval.md)"),
        "ADR-0013 needs an `Amended by` line linking ADR-0021"
    );
}
