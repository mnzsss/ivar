use super::numbered_matches;

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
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
