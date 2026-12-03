use super::{kebab, validate_slug};
use crate::domain::memory_page::PageKind;

mod kebab {
    use super::kebab;

    #[test]
    fn a_plain_title() {
        assert_eq!(kebab("Shadow tables"), "shadow-tables");
    }

    #[test]
    fn a_title_with_punctuation_and_quotes() {
        assert_eq!(kebab("Pick \"one\"!"), "pick-one");
    }

    #[test]
    fn a_title_with_separators_at_both_ends_and_in_a_row() {
        assert_eq!(kebab("  --FTS  shadow--  "), "fts-shadow");
    }

    #[test]
    fn a_title_with_digits() {
        assert_eq!(kebab("Slice 5 of 12"), "slice-5-of-12");
    }

    #[test]
    fn a_title_outside_ascii() {
        assert_eq!(kebab("Café crème"), "caf-cr-me");
    }

    #[test]
    fn an_empty_title() {
        assert_eq!(kebab(""), "");
    }
}

mod validate_slug {
    use super::{PageKind, validate_slug};

    #[test]
    fn a_kebab_slug() {
        assert_eq!(validate_slug("shadow-tables", PageKind::Decision), Ok(()));
    }

    #[test]
    fn a_slug_with_a_space_and_capitals() {
        assert_eq!(
            validate_slug("Not Kebab", PageKind::Decision),
            Err("`Not Kebab` is not a kebab-case ASCII slug".to_owned())
        );
    }

    #[test]
    fn a_slug_that_climbs_out_of_its_directory() {
        assert_eq!(
            validate_slug("../escape", PageKind::Decision),
            Err("`../escape` is not a kebab-case ASCII slug".to_owned())
        );
    }

    #[test]
    fn an_empty_slug() {
        assert_eq!(
            validate_slug("", PageKind::Decision),
            Err("`` is not a kebab-case ASCII slug".to_owned())
        );
    }

    #[test]
    fn a_numbered_slug_in_a_numbered_kind() {
        assert_eq!(
            validate_slug("001-already-numbered", PageKind::Update),
            Err("`slug` must not carry the NNN- prefix; the tool assigns it".to_owned())
        );
    }

    #[test]
    fn a_numbered_slug_in_a_kind_without_numbers() {
        assert_eq!(
            validate_slug("001-already-numbered", PageKind::Decision),
            Ok(())
        );
    }
}
