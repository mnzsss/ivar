//! The contracts guide explains the declaration, the approval, the evidence
//! format, and that valid syntax is not real behavior.

const GUIDE: &str = include_str!("../../docs/guides/contracts.md");
const INDEX: &str = include_str!("../../docs/README.md");

#[test]
fn the_guide_is_indexed_and_cites_the_declaration_and_the_approval() {
    assert!(INDEX.contains("guides/contracts.md"));
    for cited in [
        "`ivar.contracts.json`",
        "ivar script approve ivar.contracts.json",
        "ivar script approve .ivar/scripts/",
        "`deliver.contract_failed`",
        "`failed_roles`",
    ] {
        assert!(GUIDE.contains(cited), "the guide does not cite {cited}");
    }
}

#[test]
fn the_guide_shows_the_evidence_format_with_both_roles() {
    for needed in [
        r#""version": 1"#,
        r#""role": "released""#,
        r#""role": "candidate""#,
        r#""sha256""#,
        r#""passed""#,
    ] {
        assert!(
            GUIDE.contains(needed),
            "the evidence example lacks {needed}"
        );
    }
}

#[test]
fn the_guide_says_valid_syntax_is_not_real_behavior() {
    assert!(GUIDE.contains("\n## Valid syntax is not real behavior\n"));
    let flat = GUIDE.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains("syntax, not of behavior"));
}
