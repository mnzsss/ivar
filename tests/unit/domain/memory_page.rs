#![allow(clippy::unwrap_used)]

use super::*;

#[test]
fn kinds_map_to_tiers() {
    assert_eq!(PageKind::Product.tier(), Tier::Semantic);
    assert_eq!(PageKind::Procedure.tier(), Tier::Procedural);
    assert_eq!(PageKind::Session.tier(), Tier::Episodic);
    assert!(PageKind::Update.is_durable() && !PageKind::Session.is_durable());
    assert_eq!(PageKind::parse("decision"), Some(PageKind::Decision));
    assert_eq!(PageKind::parse("handoff"), None);
}

#[test]
fn a_preference_lives_in_the_shared_or_the_personal_root_and_nothing_else_does() {
    for rel in [
        "docs/memory/preference/plan-in-issues.md",
        ".ivar/memory-local/preference/plan-in-issues.md",
    ] {
        let page = build_page(
            rel,
            Ok(ParsedFrontmatter {
                meta: PageMeta::default(),
                unknown_fields: Vec::new(),
            }),
            "# Plan in issues\n",
        )
        .unwrap();
        assert_eq!(page.kind, PageKind::Preference);
        assert_eq!(page.kind.tier(), Tier::Semantic);
    }
    let front = || {
        Ok(ParsedFrontmatter {
            meta: PageMeta::default(),
            unknown_fields: Vec::new(),
        })
    };
    assert!(build_page(".ivar/memory-local/decision/x.md", front(), "").is_err());
    assert!(build_page(".ivar/memory/preference/x.md", front(), "").is_err());
}
