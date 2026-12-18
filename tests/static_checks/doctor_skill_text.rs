//! Text checks over the shipped `ivar-diagnose-hall` skill.

#![allow(clippy::panic)]

use crate::shipped::shipped;

#[test]
fn doctor_skill_diagnoses_fixes_with_consent_and_verifies() {
    let skill = shipped("skills/ivar-diagnose-hall/SKILL.md");
    assert!(
        skill.starts_with("---\nname: ivar-diagnose-hall\n"),
        "{skill}"
    );
    for needle in [
        "ivar doctor --json",
        "fix.action",
        "Ask the user before",
        "ivar doctor --fix",
        "## 4. Verify",
    ] {
        assert!(skill.contains(needle), "missing `{needle}`");
    }
}
