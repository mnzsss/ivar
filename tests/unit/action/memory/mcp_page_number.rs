use super::{next_page_number, numbered_matches};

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
    fn prefixes_of_two_and_four_digits() {
        assert_eq!(next_page_number(&names(&["12-a.md", "0042-b.md"])), 1);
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
    fn a_page_past_999_today_repeats_its_number() {
        assert_eq!(next_page_number(&names(&["999-a.md", "1000-b.md"])), 1000);
    }

    #[test]
    #[ignore = "bug: a four-digit page is not counted, so page 1000 is handed out twice"]
    fn a_page_past_999_should_get_the_next_number() {
        assert_eq!(next_page_number(&names(&["999-a.md", "1000-b.md"])), 1001);
    }
}

mod numbered_matches {
    use super::{names, numbered_matches};

    #[test]
    fn one_page_of_the_slug() {
        let dir = names(&["001-pricing.md", "002-other.md"]);
        assert_eq!(numbered_matches(&dir, "pricing"), ["001-pricing.md"]);
    }

    #[test]
    fn several_pages_of_the_slug_in_number_order() {
        let dir = names(&["004-pricing.md", "001-pricing.md"]);
        assert_eq!(
            numbered_matches(&dir, "pricing"),
            ["001-pricing.md", "004-pricing.md"]
        );
    }

    #[test]
    fn no_page_of_the_slug() {
        let dir = names(&["001-other.md"]);
        assert_eq!(numbered_matches(&dir, "pricing"), Vec::<String>::new());
    }

    #[test]
    fn a_slug_that_ends_another_slug() {
        let dir = names(&["001-old-pricing.md"]);
        assert_eq!(numbered_matches(&dir, "pricing"), Vec::<String>::new());
    }

    #[test]
    fn the_slug_under_another_extension() {
        let dir = names(&["001-pricing.cleanup.json", "001-pricing.md.bak"]);
        assert_eq!(numbered_matches(&dir, "pricing"), Vec::<String>::new());
    }

    #[test]
    fn the_slug_without_a_number_or_with_a_wrong_one() {
        let dir = names(&[
            "pricing.md",
            "01-pricing.md",
            "0001-pricing.md",
            "abc-pricing.md",
        ]);
        assert_eq!(numbered_matches(&dir, "pricing"), Vec::<String>::new());
    }
}
