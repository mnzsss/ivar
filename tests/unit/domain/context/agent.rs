#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::collections::BTreeMap;

use super::*;
use crate::domain::context::profile::{self, Layer, Layers, ProfileDef};

fn def(json: serde_json::Value) -> ProfileDef {
    serde_json::from_value(json).unwrap()
}

fn resolve(profiles: &[(&str, serde_json::Value)], name: Option<&str>) -> Resolved {
    let layers = Layers {
        hall: Layer {
            profiles: profiles
                .iter()
                .map(|(n, d)| ((*n).to_owned(), def(d.clone())))
                .collect::<BTreeMap<_, _>>(),
            default: None,
        },
        local: Layer::default(),
    };
    profile::resolve(&layers, name).unwrap()
}

#[test]
fn the_implicit_profile_never_becomes_an_agent() {
    let layers = Layers {
        hall: Layer {
            profiles: [("lean".to_owned(), ProfileDef::default())].into(),
            default: None,
        },
        local: Layer {
            profiles: [("docs".to_owned(), ProfileDef::default())].into(),
            default: None,
        },
    };
    assert_eq!(layers.names(), ["docs", "lean"]);
}

#[test]
fn an_agent_never_widens_its_session() {
    let profiles = [
        (
            "session",
            serde_json::json!({"skills": {"allow": ["a", "b"]}}),
        ),
        (
            "agent",
            serde_json::json!({"skills": {"allow": ["b", "c"]}}),
        ),
    ];
    let session = resolve(&profiles, Some("session"));
    let agent = resolve(&profiles, Some("agent"));

    let both = Resolved::intersect(&agent, &session);

    assert_eq!(both.name, "agent");
    assert_eq!(
        both.skills.unwrap().value,
        Selection::Allow(vec!["b".into()])
    );
}

#[test]
fn a_restriction_only_one_side_has_is_kept() {
    let profiles = [
        (
            "session",
            serde_json::json!({"mcp": {"docs": {"deny": ["x"]}}}),
        ),
        ("agent", serde_json::json!({"skills": {"deny": ["s"]}})),
    ];
    let session = resolve(&profiles, Some("session"));
    let agent = resolve(&profiles, Some("agent"));

    let both = Resolved::intersect(&agent, &session);

    assert_eq!(
        both.skills.unwrap().value,
        Selection::Deny(vec!["s".into()])
    );
    assert_eq!(both.mcp["docs"].value, Selection::Deny(vec!["x".into()]));
}

#[test]
fn the_implicit_session_leaves_the_agent_as_it_is() {
    let profiles = [("lean", serde_json::json!({"skills": {"deny": ["s"]}}))];
    let agent = resolve(&profiles, Some("lean"));
    let session = Resolved::implicit(profile::Choice::Implicit);

    let both = Resolved::intersect(&agent, &session);

    assert_eq!(both.skills, agent.skills);
}

#[test]
fn the_agent_names_its_profile_carries_policy_and_reports_what_it_cannot_express() {
    let profiles = [(
        "lean",
        serde_json::json!({"sources": {"deny": ["docs/x.md"]}}),
    )];
    let agent = resolve(&profiles, Some("lean"));
    let session = Resolved::implicit(profile::Choice::Implicit);
    let hall = HallName::new("acme").unwrap();
    let text = "x\n<!-- ivar:policy:start -->\nKeep.\n<!-- ivar:policy:end -->\n";

    let built = build(&agent, &session, &[], &hall, text);

    assert_eq!(built.name, "ivar-lean");
    assert!(built.description.contains("`lean`"));
    assert!(built.policy.contains("Keep."));
    assert_eq!(built.unexpressed.len(), 1);
}
