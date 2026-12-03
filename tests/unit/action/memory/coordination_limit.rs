use serde_json::json;

use super::list_limit;

#[test]
fn no_limit() {
    assert_eq!(list_limit(&json!({}), 20, 100), 20);
}

#[test]
fn a_limit_below_the_max() {
    assert_eq!(list_limit(&json!({"limit": 5}), 20, 100), 5);
}

#[test]
fn a_limit_of_zero() {
    assert_eq!(list_limit(&json!({"limit": 0}), 20, 100), 0);
}

#[test]
fn a_limit_on_the_max() {
    assert_eq!(list_limit(&json!({"limit": 100}), 20, 100), 100);
}

#[test]
fn a_limit_one_past_the_max() {
    assert_eq!(list_limit(&json!({"limit": 101}), 20, 100), 100);
}

#[test]
fn the_largest_whole_number() {
    assert_eq!(list_limit(&json!({"limit": u64::MAX}), 20, 100), 100);
}

#[test]
fn a_negative_limit() {
    assert_eq!(list_limit(&json!({"limit": -1}), 20, 100), 20);
}

#[test]
fn a_fractional_limit() {
    assert_eq!(list_limit(&json!({"limit": 2.5}), 20, 100), 20);
}

#[test]
fn a_limit_given_as_text() {
    assert_eq!(list_limit(&json!({"limit": "5"}), 20, 100), 20);
}
