//! The public global-skills docs track provider paths and finding codes.

const GUIDE: &str = include_str!("../../docs/guides/global-skills.md");
const FINDINGS: &str = include_str!("../../docs/reference/doctor-findings.md");
const ISSUE: &str = include_str!("../../src/action/global/issue.rs");
const README: &str = include_str!("../../README.md");
const INDEX: &str = include_str!("../../docs/README.md");

#[test]
fn the_guide_names_the_folder_of_every_agent() {
    for provider in ivar::domain::provider::Provider::SELECTABLE {
        let row = GUIDE
            .lines()
            .find(|line| line.starts_with('|') && line.contains(&format!("`{}`", provider.id())));
        assert!(row.is_some(), "guide has no row for {}", provider.id());
        let Some(row) = row else { continue };
        let folder = format!("`~/{}/`", provider.user_skills_dir());
        assert!(
            row.contains(&folder),
            "{} row lacks {folder}",
            provider.id()
        );
    }
}

#[test]
fn the_findings_page_names_every_code_of_the_global_skills() {
    for code in ISSUE
        .split('"')
        .skip(1)
        .step_by(2)
        .filter(|text| text.starts_with("skill."))
    {
        assert!(
            FINDINGS.contains(&format!("`{code}`")),
            "findings page lacks `{code}`"
        );
    }
}

#[test]
fn the_guide_is_in_both_indexes() {
    assert!(README.contains("docs/guides/global-skills.md"));
    assert!(INDEX.contains("guides/global-skills.md"));
}
