use std::collections::BTreeSet;

use super::{overlap, words};

fn set(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|word| (*word).to_owned()).collect()
}

mod words {
    use super::{set, words};

    #[test]
    fn a_plain_title() {
        assert_eq!(words("Shadow tables"), set(&["shadow", "tables"]));
    }

    #[test]
    fn a_title_with_punctuation_and_a_repeated_word() {
        assert_eq!(
            words("FTS: shadow, shadow-tables!"),
            set(&["fts", "shadow", "tables"])
        );
    }

    #[test]
    fn a_title_outside_ascii() {
        assert_eq!(words("Café CRÈME"), set(&["café", "crème"]));
    }

    #[test]
    fn an_empty_title() {
        assert_eq!(words(""), set(&[]));
    }
}

mod overlap {
    use super::{overlap, set};

    #[test]
    fn the_same_words() {
        assert!((overlap(&set(&["a", "b"]), &set(&["a", "b"])) - 1.0).abs() < f64::EPSILON);
    }

    #[test]
    fn one_extra_word_in_five() {
        let a = set(&["fts", "shadow", "tables", "break", "doctor"]);
        let b = set(&["fts", "shadow", "tables", "break", "the", "doctor"]);
        assert!((overlap(&a, &b) - 5.0 / 6.0).abs() < f64::EPSILON);
    }

    #[test]
    fn no_word_in_common() {
        assert!(overlap(&set(&["a"]), &set(&["b"])).abs() < f64::EPSILON);
    }

    #[test]
    fn two_empty_titles() {
        assert!(overlap(&set(&[]), &set(&[])).abs() < f64::EPSILON);
    }
}
