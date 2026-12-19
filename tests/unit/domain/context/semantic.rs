#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::domain::context::source::content_hash;

const A: &str = "instruction:AGENTS.md";
const B: &str = "skill:.ivar/skills/release/SKILL.md";
const POLICY: &str = "policy:HALL.md#L1-3";
const DECISION: &str = "memory:docs/memory/decision/old.md";

fn known() -> BTreeMap<String, Known> {
    [(A, false), (B, false), (POLICY, true), (DECISION, false)]
        .into_iter()
        .map(|(id, policy)| {
            (
                id.to_owned(),
                Known {
                    hash: content_hash(id.as_bytes()),
                    policy,
                },
            )
        })
        .collect()
}

fn run(json: &str) -> Validated {
    validate(parse(json).unwrap(), &known(), "2026-01-01T00:00:00Z")
}

fn finding(code: &str, ids: &[&str], confidence: &str) -> String {
    format!(
        r#"{{"code":"{code}","source_ids":{ids:?},"confidence":"{confidence}","action":"decide"}}"#
    )
}

fn response(findings: &[String]) -> String {
    format!(
        r#"{{"schema_version":1,"findings":[{}],"proposals":[]}}"#,
        findings.join(",")
    )
}

#[test]
fn the_response_is_read_from_prose_a_fence_or_bare() {
    let bare = response(&[]);
    assert!(parse(&bare).is_ok());
    assert!(parse(&format!("Here you go:\n```json\n{bare}\n```\nDone.")).is_ok());
    assert!(parse(&format!("result {bare} end")).is_ok());
}

#[test]
fn a_malformed_response_is_an_error_not_an_empty_result() {
    assert_eq!(parse("no json at all").unwrap_err(), Malformed::NoJson);
    assert_eq!(parse("{\"findings\":[]}").unwrap_err(), Malformed::Shape);
    assert_eq!(
        parse("{\"schema_version\":2,\"findings\":[]}").unwrap_err(),
        Malformed::Schema(2)
    );
    assert_eq!(
        parse("{\"schema_version\":1,\"findings\":\"x\"}").unwrap_err(),
        Malformed::Shape
    );
}

#[test]
fn conflict_and_stale_need_two_resolvable_sources() {
    let out = run(&response(&[
        finding("context.conflict", &[A], "high"),
        finding("context.conflict", &[A, "instruction:ghost.md"], "high"),
        finding("context.stale_semantic", &[DECISION], "high"),
        finding("context.conflict", &[A, B], "high"),
    ]));
    assert_eq!(out.findings.len(), 1);
    assert_eq!(out.findings[0].source_ids, vec![A, B]);
    assert_eq!(out.dropped, 3);
}

#[test]
fn skill_hypotheses_require_exact_skill_source_cardinality() {
    let mut sources = known();
    sources.insert(
        "skill:.ivar/skills/deploy/SKILL.md".to_owned(),
        Known {
            hash: content_hash(b"second skill"),
            policy: false,
        },
    );
    let out = validate(
        parse(&response(&[
            finding("context.skill_generic", &[B], "medium"),
            finding("context.skill_generic", &[A], "medium"),
            finding(
                "context.skill_ambiguous",
                &[B, "skill:.ivar/skills/deploy/SKILL.md"],
                "medium",
            ),
            finding(
                "context.skill_ambiguous",
                &[B, "skill:ghost/SKILL.md"],
                "medium",
            ),
            finding("context.skill_overlap", &[B], "low"),
        ]))
        .unwrap(),
        &sources,
        "2026-01-01T00:00:00Z",
    );
    assert_eq!(out.findings.len(), 2);
    assert!(
        out.findings
            .iter()
            .any(|f| f.code == "context.skill_generic")
    );
    assert!(
        out.findings
            .iter()
            .any(|f| f.code == "context.skill_ambiguous")
    );
    assert_eq!(out.dropped, 3);
}

#[test]
fn a_finding_without_a_valid_confidence_is_dropped() {
    let none = r#"{"code":"context.conflict","source_ids":["instruction:AGENTS.md","skill:.ivar/skills/release/SKILL.md"]}"#;
    let out = run(&response(&[
        none.to_owned(),
        finding("context.conflict", &[A, B], "certain"),
    ]));
    assert!(out.findings.is_empty());
}

#[test]
fn an_unknown_code_is_dropped_and_a_severity_is_never_read() {
    let out = run(&response(&[finding("context.size", &[A, B], "high")]));
    assert!(out.findings.is_empty());
}

#[test]
fn a_policy_region_may_be_cited_but_never_called_stale_or_too_broad() {
    let out = run(&response(&[
        finding("context.conflict", &[A, POLICY], "medium"),
        finding("context.stale_semantic", &[POLICY, A], "medium"),
        finding("context.scope_too_broad", &[POLICY], "medium"),
        finding("context.stale_semantic", &[DECISION, POLICY], "medium"),
    ]));
    let codes: Vec<_> = out.findings.iter().map(|f| f.code).collect();
    assert_eq!(codes, vec!["context.conflict", "context.stale_semantic"]);
    assert_eq!(out.findings[1].source_ids, vec![DECISION, POLICY]);
}

#[test]
fn a_repeated_finding_is_kept_once() {
    let one = finding("context.conflict", &[A, B], "high");
    let flipped = finding("context.conflict", &[B, A], "low");
    assert_eq!(run(&response(&[one, flipped])).findings.len(), 1);
}

fn proposal(destination: &str, kind: &str, source: Option<&str>, edit: bool) -> String {
    let source = source.map_or(String::new(), |s| format!(r#","source":"{s}""#));
    let edit = if edit {
        format!(
            r#","edit":"--- a/{destination}\n+++ b/{destination}\n@@ -1 +1 @@\n-old\n+new\n","sources":[{{"path":"{destination}","sha256":"ab"}}]"#
        )
    } else {
        r#","sources":[]"#.to_owned()
    };
    format!(
        r#"{{"schema_version":1,"id":"forged000000","layer":"deterministic","origin":{{"path":"AGENTS.md","source":"{A}"}},"destination":{{"path":"{destination}","kind":"{kind}","exists":true{source}}},"reason":"why","evidence":["context.conflict","{A}","a secret quote"],"applicable":true,"created_at":"x"{edit}}}"#
    )
}

fn with_proposals(proposals: &[String]) -> Validated {
    run(&format!(
        r#"{{"schema_version":1,"findings":[],"proposals":[{}]}}"#,
        proposals.join(",")
    ))
}

#[test]
fn a_proposal_is_semantic_with_an_id_ivar_computed_and_evidence_of_ids_only() {
    let out = with_proposals(&[proposal("AGENTS.md", "instruction", Some(A), true)]);
    let p = &out.proposals[0];
    assert_eq!(p.layer, Layer::Semantic);
    assert!(p.id_matches());
    assert_ne!(p.id, "forged000000");
    assert_eq!(p.evidence, vec!["context.conflict", A]);
    assert!(p.applicable && p.edit.is_some());
}

#[test]
fn no_proposal_edits_a_policy_region_or_a_decision_page() {
    let out = with_proposals(&[
        proposal("HALL.md", "policy", None, true),
        proposal("HALL.md", "instruction", Some(POLICY), true),
        proposal(
            "docs/memory/decision/old.md",
            "memory",
            Some(DECISION),
            true,
        ),
    ]);
    assert_eq!(out.proposals.len(), 3);
    for p in &out.proposals {
        assert!(!p.applicable, "{p:?}");
        assert!(p.edit.is_none() && p.sources.is_empty());
    }
}

#[test]
fn a_diff_that_names_another_file_than_the_destination_is_not_applicable() {
    let forged = proposal("AGENTS.md", "instruction", Some(A), true)
        .replace(r"+++ b/AGENTS.md", r"+++ b/docs/memory/decision/old.md");
    let out = with_proposals(&[forged]);
    let p = &out.proposals[0];
    assert!(!p.applicable && p.edit.is_none() && p.sources.is_empty());
}

#[test]
fn a_proposal_outside_the_hall_or_with_an_unknown_source_is_dropped() {
    let out = with_proposals(&[
        proposal("../outside.md", "instruction", None, true),
        proposal("/etc/passwd", "instruction", None, true),
        proposal(
            "AGENTS.md",
            "instruction",
            Some("instruction:ghost.md"),
            true,
        ),
        proposal("AGENTS.md", "weird", None, false),
    ]);
    assert!(out.proposals.is_empty());
    assert_eq!(out.dropped, 4);
}

#[test]
fn the_cache_key_changes_with_a_hash_a_skill_version_or_an_id() {
    let base = cache_key(&known(), "v1");
    assert_eq!(base, cache_key(&known(), "v1"));
    assert_ne!(base, cache_key(&known(), "v2"));
    let mut changed = known();
    changed.get_mut(A).unwrap().hash = "other".into();
    assert_ne!(base, cache_key(&changed, "v1"));
    let mut fewer = known();
    fewer.remove(B);
    assert_ne!(base, cache_key(&fewer, "v1"));
}

#[test]
fn the_cache_holds_codes_ids_severity_and_confidence_and_nothing_else() {
    let accepted = run(&response(&[finding("context.conflict", &[A, B], "low")])).findings;
    let cache = Cache::of("k", &accepted);
    let json = serde_json::to_value(&cache).unwrap();
    let entry = json["findings"][0].as_object().unwrap();
    let mut keys: Vec<_> = entry.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["code", "confidence", "severity", "source_ids"]);
    assert_eq!(entry["severity"], "warning");
    assert!(!json.to_string().contains("decide"));
}

#[test]
fn a_cache_is_reused_only_for_its_key_and_known_sources() {
    let accepted = run(&response(&[finding("context.conflict", &[A, B], "low")])).findings;
    let cache = Cache::of("k", &accepted);
    assert_eq!(cache.reuse("k", &known()).unwrap().len(), 1);
    assert!(cache.reuse("other", &known()).is_none());
    let mut fewer = known();
    fewer.remove(B);
    assert!(cache.reuse("k", &fewer).is_none());
    let mut forged = cache.clone();
    forged.findings[0].severity = "error".into();
    assert!(forged.reuse("k", &known()).is_none());
    forged.findings[0].severity = "warning".into();
    forged.findings[0].code = "context.size".into();
    assert!(forged.reuse("k", &known()).is_none());
}

fn hashes(ids: &[&str]) -> BTreeMap<String, String> {
    let known = known();
    ids.iter()
        .map(|id| ((*id).to_owned(), known[*id].hash.clone()))
        .collect()
}

fn batch(ids: &[&str]) -> Batch {
    ids.iter().map(|id| ((*id).to_owned(), 0..10)).collect()
}

#[test]
fn coverage_counts_candidates_analysed_at_their_current_text() {
    assert_eq!(coverage(&BTreeMap::new(), &known()), (0, 3));
    let mut covered = hashes(&[A, B, POLICY]);
    assert_eq!(coverage(&covered, &known()), (2, 3));
    covered.insert(A.to_owned(), "older text".to_owned());
    assert_eq!(coverage(&covered, &known()), (1, 3));
}

#[test]
fn an_old_finding_stays_only_while_unchanged_and_not_looked_at_again() {
    let accepted = run(&response(&[finding("context.conflict", &[A, B], "low")])).findings;
    let mut cache = Cache::of("k", &accepted);
    cache.covered = hashes(&[A, B]);
    assert_eq!(cache.carried(&known(), &batch(&[A])).len(), 1);
    assert!(cache.carried(&known(), &batch(&[A, B])).is_empty());
    let mut changed = known();
    changed.get_mut(B).unwrap().hash = "other".into();
    assert!(cache.carried(&changed, &batch(&[DECISION])).is_empty());
}

#[test]
fn a_finding_on_a_later_piece_is_checked_again_only_with_that_piece() {
    let mut accepted = run(&response(&[finding("context.conflict", &[A, B], "low")])).findings;
    let second: Batch = [(A.to_owned(), 10..20), (B.to_owned(), 0..10)].into();
    accepted[0].pieces = pieces_of(&accepted[0].source_ids, &second);
    assert_eq!(accepted[0].pieces, [(A.to_owned(), 10)].into());
    let mut cache = Cache::of("k", &accepted);
    cache.covered = hashes(&[A, B]);
    let stored: Cache = serde_json::from_value(serde_json::to_value(&cache).unwrap()).unwrap();
    assert_eq!(stored.carried(&known(), &batch(&[A, B])).len(), 1);
    assert!(stored.carried(&known(), &second).is_empty());
}

#[test]
fn a_finding_on_a_source_read_in_part_stays_until_the_source_changes() {
    let accepted = run(&response(&[finding("context.conflict", &[A, B], "low")])).findings;
    let mut cache = Cache::of("k", &accepted);
    cache.covered = hashes(&[B]);
    let hash = known()[A].hash.clone();
    cache
        .partial
        .insert(A.to_owned(), Progress { hash, offset: 1 });
    // B was sent again and A was not.
    assert_eq!(cache.carried(&known(), &batch(&[B])).len(), 1);
    let mut changed = known();
    changed.get_mut(A).unwrap().hash = "other".into();
    assert!(cache.carried(&changed, &batch(&[B])).is_empty());
}

#[test]
fn a_cache_of_an_older_version_counts_as_empty() {
    assert!(Cache::of("k", &[]).current().is_some());
    let old: Cache =
        serde_json::from_str(r#"{"schema_version":1,"key":"k","findings":[]}"#).unwrap();
    assert!(old.covered.is_empty());
    // Nothing of an older cache is reused, and with nothing covered every
    // candidate counts as uncovered, so rotation restarts from the beginning.
    assert!(old.reuse("k", &known()).is_none());
    assert_eq!(coverage(&old.covered, &known()).0, 0);
    assert!(old.current().is_none());
    // One that does not say which skill wrote it loads, as another version.
    let unversioned: Cache =
        serde_json::from_str(r#"{"schema_version":2,"key":"k","findings":[]}"#).unwrap();
    assert!(unversioned.skill_version.is_empty() && unversioned.partial.is_empty());
    assert_eq!(unversioned.turns, Turns::default());
}

#[test]
fn a_proposal_without_an_id_or_with_grouped_evidence_keeps_the_findings() {
    // The shape an agent printed in a real run: no `id` (the skill says ivar
    // computes it) and `evidence` grouped by kind instead of a flat list.
    let json = format!(
        r#"{{"schema_version":1,"findings":[{}],"proposals":[{{
            "schema_version":1,"layer":"semantic",
            "origin":{{"path":"AGENTS.md","source":"{A}"}},
            "destination":{{"path":"AGENTS.md","source":"{A}","kind":"instruction","exists":true}},
            "reason":"mark it","evidence":{{"findings":["context.stale_semantic"],"source_ids":["{A}","{B}"]}},
            "sources":[],"applicable":false,"created_at":"2026-12-16T00:00:00Z"}}]}}"#,
        finding("context.stale_semantic", &[A, B], "medium")
    );
    let out = run(&json);
    assert_eq!(out.findings.len(), 1);
    assert_eq!(out.proposals.len(), 1);
    assert!(!out.proposals[0].id.is_empty());
    assert_eq!(
        out.proposals[0].evidence,
        vec![
            "context.stale_semantic".to_owned(),
            A.to_owned(),
            B.to_owned()
        ]
    );
}

#[test]
fn one_unreadable_proposal_is_dropped_without_losing_the_rest() {
    let json = format!(
        r#"{{"schema_version":1,"findings":[{}],"proposals":[{{"reason":"no shape"}},{}]}}"#,
        finding("context.conflict", &[A, B], "high"),
        proposal("AGENTS.md", "instruction", Some(A), true)
    );
    let out = run(&json);
    assert_eq!(out.findings.len(), 1);
    assert_eq!(out.proposals.len(), 1);
    assert_eq!(out.dropped, 1);
}
