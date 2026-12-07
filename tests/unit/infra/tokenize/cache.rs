#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

const TEXT: &str = "cache me if you can";

#[test]
fn the_same_content_and_model_is_counted_once() {
    let mut cache = TokenCache::new();
    let first = cache.estimate("gpt-4o", TEXT);
    let second = cache.estimate("gpt-4o", TEXT);
    assert_eq!(first, second);
    assert_eq!(cache.counted(), 1);
    assert_eq!(cache.len(), 1);
}

#[test]
fn a_different_method_does_not_share_an_entry() {
    let mut cache = TokenCache::new();
    let exact = cache.estimate("gpt-4o", TEXT);
    let estimate = cache.estimate("claude-sonnet-5-5", TEXT);
    assert_ne!(exact.basis.method, estimate.basis.method);
    assert_eq!(cache.counted(), 2);
}

#[test]
fn the_same_method_with_another_encoder_or_family_does_not_share_an_entry() {
    let mut cache = TokenCache::new();
    let o200k = cache.estimate("gpt-4o", TEXT);
    let cl100k = cache.estimate("gpt-4", TEXT);
    assert_eq!(o200k.basis.method, cl100k.basis.method);
    assert_ne!(o200k, cl100k);

    let claude = cache.estimate("claude-sonnet-5-5", TEXT);
    let qwen = cache.estimate("qwen3-coder", TEXT);
    assert_eq!(claude.basis.method, qwen.basis.method);
    assert_ne!(claude.max, qwen.max);
    assert_eq!(cache.counted(), 4);
}

#[test]
fn different_content_is_counted_separately() {
    let mut cache = TokenCache::new();
    cache.estimate("gpt-4o", TEXT);
    cache.estimate("gpt-4o", "something else");
    assert_eq!(cache.len(), 2);
    assert!(!cache.is_empty());
}
