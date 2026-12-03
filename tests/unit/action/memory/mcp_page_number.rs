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
    fn pages_of_the_slug_either_side_of_999() {
        let dir = names(&["1000-pricing.md", "999-pricing.md"]);
        assert_eq!(
            numbered_matches(&dir, "pricing"),
            ["999-pricing.md", "1000-pricing.md"]
        );
    }

    #[test]
    fn a_page_of_the_slug_with_four_digits() {
        let dir = names(&["0001-pricing.md"]);
        assert_eq!(numbered_matches(&dir, "pricing"), ["0001-pricing.md"]);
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
        let dir = names(&["pricing.md", "01-pricing.md", "abc-pricing.md"]);
        assert_eq!(numbered_matches(&dir, "pricing"), Vec::<String>::new());
    }
}
