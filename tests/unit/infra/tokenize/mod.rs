#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;

const TEXT: &str = "The quick brown fox jumps over the lazy dog, again and again.";

#[test]
fn openai_models_on_o200k_are_exact() {
    let tokens = estimate("gpt-4o", TEXT);
    assert_eq!(tokens.basis.method, Method::Exact);
    assert_eq!(tokens.basis.encoder, Encoder::O200kBase);
    assert_eq!(tokens.min, tokens.max);
    assert_eq!(
        tokens.min,
        u64::try_from(
            tiktoken_rs::o200k_base_singleton()
                .encode_ordinary(TEXT)
                .len()
        )
        .unwrap()
    );
}

#[test]
fn openai_models_on_cl100k_are_exact_with_their_own_encoder() {
    for model in ["gpt-4", "gpt-3.5-turbo", "gpt-4-0125-preview"] {
        let tokens = estimate(model, TEXT);
        assert_eq!(tokens.basis.method, Method::Exact, "{model}");
        assert_eq!(tokens.basis.encoder, Encoder::Cl100kBase, "{model}");
        assert_eq!(tokens.min, tokens.max, "{model}");
        assert_eq!(
            tokens.min,
            u64::try_from(
                tiktoken_rs::cl100k_base_singleton()
                    .encode_ordinary(TEXT)
                    .len()
            )
            .unwrap(),
            "{model}"
        );
    }
}

#[test]
fn an_openai_model_without_an_embedded_encoding_is_never_exact() {
    for model in ["gpt-2", "text-davinci-003", "gpt-future-9"] {
        let tokens = estimate(model, TEXT);
        assert_eq!(tokens.basis.family, Family::OpenAi, "{model}");
        assert_eq!(tokens.basis.method, Method::Estimate, "{model}");
        assert!(tokens.max > tokens.min, "{model}");
    }
}

#[test]
fn anthropic_and_local_models_are_ranges() {
    let claude = estimate("claude-sonnet-5-5", TEXT);
    assert_eq!(claude.basis.family, Family::Anthropic);
    assert_eq!(claude.basis.method, Method::Estimate);
    assert!(claude.max > claude.min);

    let qwen = estimate("qwen3-coder", TEXT);
    assert_eq!(qwen.basis.family, Family::Local);
    assert_eq!(qwen.basis.method, Method::Estimate);
    assert!(qwen.max > claude.max, "the local range is the wider one");
}

#[test]
fn a_provider_prefix_does_not_change_the_family() {
    assert_eq!(
        estimate("anthropic/claude-opus-5-5", TEXT).basis,
        estimate("claude-opus-5-5", TEXT).basis
    );
    assert_eq!(
        estimate("openai/gpt-4o", TEXT).basis,
        estimate("gpt-4o", TEXT).basis
    );
}

#[test]
fn bytes_are_the_canonical_unit_and_ride_along() {
    let tokens = estimate("gpt-4o", "héllo");
    assert_eq!(tokens.bytes, 6);
}

#[test]
fn empty_text_is_zero_tokens() {
    let tokens = estimate("claude-sonnet-5-5", "");
    assert_eq!((tokens.min, tokens.max, tokens.bytes), (0, 0, 0));
}

#[test]
fn changing_the_model_changes_the_method() {
    assert_ne!(
        estimate("gpt-4o", TEXT).basis.method,
        estimate("claude-sonnet-5-5", TEXT).basis.method
    );
}

#[test]
fn numbers_made_with_different_methods_are_incomparable() {
    let exact = estimate("gpt-4o", TEXT);
    let estimated = estimate("claude-sonnet-5-5", TEXT);
    assert_eq!(exact.compare(&estimated), Comparison::Incomparable);
    assert_eq!(estimated.compare(&exact), Comparison::Incomparable);
}

#[test]
fn numbers_made_with_different_encoders_or_families_are_incomparable() {
    let o200k = estimate("gpt-4o", TEXT);
    let cl100k = estimate("gpt-4", TEXT);
    assert_eq!(o200k.compare(&cl100k), Comparison::Incomparable);

    let claude = estimate("claude-sonnet-5-5", TEXT);
    let qwen = estimate("qwen3-coder", TEXT);
    assert_eq!(claude.compare(&qwen), Comparison::Incomparable);
}

#[test]
fn numbers_made_with_different_factor_versions_are_incomparable() {
    let now = estimate("claude-sonnet-5-5", TEXT);
    let mut older = now.clone();
    older.basis.factors_version = FACTORS_VERSION + 1;
    assert_eq!(now.compare(&older), Comparison::Incomparable);
}

#[test]
fn comparable_numbers_are_ordered_by_range() {
    let short = estimate("gpt-4o", "hi");
    let long = estimate("gpt-4o", TEXT);
    assert_eq!(short.compare(&long), Comparison::Less);
    assert_eq!(long.compare(&short), Comparison::Greater);
    assert_eq!(long.compare(&long), Comparison::Overlapping);
}

#[test]
fn every_number_names_its_method_and_versions() {
    let exact = estimate("gpt-4o", TEXT).to_string();
    assert!(exact.contains("exact"), "{exact}");
    assert!(exact.contains("o200k_base"), "{exact}");
    assert!(
        exact.contains(&format!("factors v{FACTORS_VERSION}")),
        "{exact}"
    );

    let range = estimate("claude-sonnet-5-5", TEXT).to_string();
    assert!(range.contains("estimate"), "{range}");
    assert!(range.contains("uncalibrated"), "{range}");
    assert!(range.contains("1.00-1.30"), "{range}");
    assert!(!range.contains("exact"), "{range}");
}

#[test]
fn estimation_needs_no_network() {
    // The vocabularies are compiled in, so the estimate comes out with nothing
    // to download. The test cannot cut the network portably, so it pins the
    // cause instead: the tokenizer crate's dependency tree holds no network
    // client, and none can be added without failing here.
    let lock = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.lock")).unwrap();
    let block = lock
        .split("[[package]]")
        .find(|package| package.contains("name = \"tiktoken-rs\""))
        .expect("tiktoken-rs is locked");
    for client in [
        "reqwest",
        "ureq",
        "hyper",
        "curl",
        "isahc",
        "attohttpc",
        "async-openai",
    ] {
        assert!(
            !block.contains(&format!("\"{client}")),
            "tiktoken-rs depends on {client}"
        );
    }
    assert!(estimate("gpt-4o", TEXT).min > 0);
}
