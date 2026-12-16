#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;

fn repos() -> Vec<RepoName> {
    ["api", "web"]
        .iter()
        .map(|name| RepoName::new(*name).unwrap())
        .collect()
}

fn doc(contract: &str) -> String {
    format!(r#"{{"version":1,"contracts":[{contract}]}}"#)
}

fn contract_with(id: &str, producer_paths: &str, consumer_repo: &str) -> String {
    format!(
        r#"{{"id":"{id}","decision":"checkout-payload",
        "producer":{{"repo":"api","paths":{producer_paths}}},
        "consumer":{{"repo":"{consumer_repo}","paths":["src/checkout"]}},
        "script":"verify-checkout.sh"}}"#
    )
}

fn refusal(text: &str) -> String {
    let failure = parse_contracts(text, &repos()).unwrap_err();
    assert_eq!(failure.code, INVALID_CODE);
    failure.what
}

#[test]
fn a_valid_declaration_parses_in_ascending_id_order() {
    let text = doc(&format!(
        "{},{}",
        contract_with("zeta", r#"["schema","src/checkout"]"#, "web"),
        contract_with("alpha", r#"["schema"]"#, "web")
    ));
    let contracts = parse_contracts(&text, &repos()).unwrap();
    let ids: Vec<_> = contracts.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["alpha", "zeta"]);
    assert_eq!(contracts[1].producer.paths, ["schema", "src/checkout"]);
}

#[test]
fn an_empty_list_is_valid() {
    assert!(parse_contracts(&doc(""), &repos()).unwrap().is_empty());
}

#[test]
fn a_path_equal_to_or_beneath_a_prefix_is_covered() {
    let side = ContractSide {
        repo: RepoName::new("api").unwrap(),
        paths: vec!["src/checkout".to_owned()],
    };
    assert!(side.covers("src/checkout"));
    assert!(side.covers("src/checkout/a/b.rs"));
    assert!(!side.covers("src/checkout2/a.rs"));
    assert!(!side.covers("src"));
}

#[test]
fn bad_paths_are_refused_with_the_contract_and_reason() {
    for bad in [
        r#"[]"#,
        r#"[""]"#,
        r#"["/abs"]"#,
        r#"["a\\b"]"#,
        r#"["src/*"]"#,
        r#"["a/../b"]"#,
        r#"["./a"]"#,
        r#"["a//b"]"#,
        r#"["a/"]"#,
        r#"["."]"#,
    ] {
        let what = refusal(&doc(&contract_with("alpha", bad, "web")));
        assert!(what.contains("contract `alpha`"), "{bad}: {what}");
        assert!(what.contains("producer.paths"), "{bad}: {what}");
    }
}

#[test]
fn structural_errors_are_refused() {
    let ok = contract_with("alpha", r#"["schema"]"#, "web");
    // Unknown repo, same repo on both sides, duplicate id, bad id/decision/script.
    assert!(refusal(&doc(&contract_with("alpha", r#"["s"]"#, "ghost"))).contains("consumer.repo"));
    assert!(refusal(&doc(&contract_with("alpha", r#"["s"]"#, "api"))).contains("different repos"));
    assert!(refusal(&doc(&format!("{ok},{ok}"))).contains("more than once"));
    assert!(refusal(&doc(&contract_with("Bad_Id", r#"["s"]"#, "web"))).contains("kebab-case"));
    assert!(refusal(&doc(&ok.replace("checkout-payload", "../x"))).contains("decision"));
    assert!(refusal(&doc(&ok.replace("verify-checkout.sh", "../x.sh"))).contains("script"));
    assert!(refusal(&doc(&ok.replace("verify-checkout.sh", ".hidden"))).contains("script"));
}

#[test]
fn closed_fields_and_version_are_enforced_without_echoing_content() {
    let ok = contract_with("alpha", r#"["schema"]"#, "web");
    let extra = ok.replacen('{', r#"{"secret-token-xyz":1,"#, 1);
    let what = refusal(&doc(&extra));
    assert!(!what.contains("secret-token-xyz"), "{what}");
    assert!(refusal(r#"{"version":2,"contracts":[]}"#).contains("version"));
    assert!(!refusal("not json secret-token-xyz").contains("secret-token-xyz"));
}
