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

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

mod next_page_number {
    use super::{names, next_page_number};

    #[test]
    fn an_empty_directory() {
        assert_eq!(next_page_number(&names(&[])), 1);
    }

    #[test]
    fn one_page() {
        assert_eq!(next_page_number(&names(&["138-delivery-events.md"])), 139);
    }

    #[test]
    fn a_cleanup_record_past_the_last_page() {
        let dir = names(&["138-delivery-events.md", "139-memory-pages.cleanup.json"]);
        assert_eq!(next_page_number(&dir), 140);
    }

    #[test]
    fn pages_listed_out_of_order() {
        assert_eq!(
            next_page_number(&names(&["007-b.md", "012-c.md", "003-a.md"])),
            13
        );
    }

    #[test]
    fn a_prefix_of_two_digits() {
        assert_eq!(next_page_number(&names(&["12-a.md"])), 1);
    }

    #[test]
    fn a_prefix_of_four_digits() {
        assert_eq!(next_page_number(&names(&["0042-b.md"])), 43);
    }

    #[test]
    fn a_prefix_of_three_letters() {
        assert_eq!(next_page_number(&names(&["abc-a.md"])), 1);
    }

    #[test]
    fn a_name_without_a_dash() {
        assert_eq!(next_page_number(&names(&["README.md"])), 1);
    }

    #[test]
    fn the_last_three_digit_number() {
        assert_eq!(next_page_number(&names(&["999-a.md"])), 1000);
    }

    #[test]
    fn a_page_past_999() {
        assert_eq!(next_page_number(&names(&["999-a.md", "1000-b.md"])), 1001);
    }

    #[test]
    fn the_highest_number_a_page_can_carry() {
        assert_eq!(
            next_page_number(&names(&["4294967295-a.md"])),
            4_294_967_295
        );
    }

    #[test]
    fn a_number_too_large_to_read() {
        assert_eq!(next_page_number(&names(&["4294967296-a.md"])), 1);
    }
}
