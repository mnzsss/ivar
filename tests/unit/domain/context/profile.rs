#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use super::*;

fn allow(names: &[&str]) -> Selection {
    Selection::Allow(names.iter().map(|n| (*n).to_owned()).collect())
}

fn deny(names: &[&str]) -> Selection {
    Selection::Deny(names.iter().map(|n| (*n).to_owned()).collect())
}

fn layer(profiles: &[(&str, ProfileDef)], default: Option<&str>) -> Layer {
    Layer {
        profiles: profiles
            .iter()
            .map(|(n, d)| ((*n).to_owned(), d.clone()))
            .collect(),
        default: default.map(str::to_owned),
    }
}

fn skills(selection: Selection) -> ProfileDef {
    ProfileDef {
        skills: Some(selection),
        ..ProfileDef::default()
    }
}

fn layers(hall: Layer, local: Layer) -> Layers {
    Layers { hall, local }
}

fn codes(problems: &[Problem]) -> Vec<&'static str> {
    problems.iter().map(|p| p.code).collect()
}

#[test]
fn nothing_declared_resolves_to_the_implicit_profile_with_the_old_hash() {
    let resolved = resolve(&Layers::default(), None).unwrap();
    assert_eq!(resolved.name, "all");
    assert_eq!(resolved.chosen_by, Choice::Implicit);
    assert!(resolved.is_unrestricted());
    assert_eq!(resolved.hash, content_hash(b"all"));
    assert!(resolved.settings().is_empty());
}

#[test]
fn the_default_comes_from_local_before_hall_and_an_explicit_choice_beats_both() {
    let hall = layer(
        &[
            ("lean", skills(allow(&["a"]))),
            ("wide", skills(deny(&["z"]))),
            ("tiny", skills(allow(&[]))),
        ],
        Some("lean"),
    );
    let mut local = layer(&[], None);

    let by_hall = resolve(&layers(hall.clone(), local.clone()), None).unwrap();
    assert_eq!(
        (by_hall.name.as_str(), by_hall.chosen_by),
        ("lean", Choice::Hall)
    );

    local.default = Some("wide".to_owned());
    let by_local = resolve(&layers(hall.clone(), local.clone()), None).unwrap();
    assert_eq!(
        (by_local.name.as_str(), by_local.chosen_by),
        ("wide", Choice::Local)
    );

    let explicit = resolve(&layers(hall, local), Some("tiny")).unwrap();
    assert_eq!(
        (explicit.name.as_str(), explicit.chosen_by),
        ("tiny", Choice::Explicit)
    );
}

#[test]
fn explicit_all_overrides_a_declared_default() {
    let hall = layer(&[("lean", skills(allow(&["a"])))], Some("lean"));
    let resolved = resolve(&layers(hall, layer(&[], None)), Some("all")).unwrap();
    assert!(resolved.is_unrestricted());
    assert_eq!(resolved.chosen_by, Choice::Explicit);
}

#[test]
fn a_local_layer_narrows_a_hall_profile_and_shows_where_each_setting_came_from() {
    let hall = layer(
        &[(
            "dev",
            ProfileDef {
                skills: Some(allow(&["a", "b", "c"])),
                ivar_tools: Some(vec!["graph".into(), "memory".into()]),
                ..ProfileDef::default()
            },
        )],
        None,
    );
    let local = layer(&[("dev", skills(allow(&["b", "a"])))], None);
    let resolved = resolve(&layers(hall, local), Some("dev")).unwrap();

    let settings = resolved.settings();
    assert_eq!(settings[0].key, "skills");
    assert_eq!(settings[0].value, serde_json::json!({"allow": ["a", "b"]}));
    assert_eq!(settings[0].origin, "local:dev");
    assert_eq!(settings[1].key, "ivar_tools");
    assert_eq!(settings[1].origin, "hall:dev");
}

#[test]
fn a_local_layer_cannot_widen_a_hall_profile() {
    let hall = layer(&[("dev", skills(allow(&["a"])))], None);
    let local = layer(&[("dev", skills(allow(&["a", "b"])))], None);
    let err = resolve(&layers(hall, local), Some("dev")).unwrap_err();
    assert_eq!(codes(&err), ["profile.widens"]);
    assert_eq!(err[0].subject, "dev.skills");
}

#[test]
fn deny_lists_only_grow_and_an_allow_may_not_name_what_the_hall_denies() {
    let hall = layer(&[("dev", skills(deny(&["x"])))], None);
    let more = layer(&[("dev", skills(deny(&["y"])))], None);
    let resolved = resolve(&layers(hall.clone(), more), Some("dev")).unwrap();
    assert_eq!(resolved.skills.unwrap().value, deny(&["x", "y"]));

    let back = layer(&[("dev", skills(allow(&["x"])))], None);
    assert!(resolve(&layers(hall, back), Some("dev")).is_err());
}

#[test]
fn a_local_layer_adds_profiles_and_may_extend_a_hall_one() {
    let hall = layer(&[("base", skills(allow(&["a", "b"])))], None);
    let local = layer(
        &[(
            "mine",
            ProfileDef {
                extends: Some("base".into()),
                skills: Some(allow(&["a"])),
                ..ProfileDef::default()
            },
        )],
        Some("mine"),
    );
    let resolved = resolve(&layers(hall, local), None).unwrap();
    assert_eq!(resolved.name, "mine");
    assert_eq!(resolved.skills.unwrap().value, allow(&["a"]));
}

#[test]
fn a_child_inherits_what_it_does_not_set_and_keeps_the_parents_origin() {
    let hall = layer(
        &[
            ("base", skills(allow(&["a"]))),
            (
                "child",
                ProfileDef {
                    extends: Some("base".into()),
                    ..ProfileDef::default()
                },
            ),
        ],
        None,
    );
    let resolved = resolve(&layers(hall, Layer::default()), Some("child")).unwrap();
    assert_eq!(resolved.settings()[0].origin, "hall:base");
}

#[test]
fn extends_goes_one_level_deep_and_never_in_a_circle() {
    let extending = |parent: &str| ProfileDef {
        extends: Some(parent.into()),
        ..ProfileDef::default()
    };
    let deep = layer(
        &[
            ("a", extending("b")),
            ("b", extending("c")),
            ("c", ProfileDef::default()),
        ],
        None,
    );
    let err = resolve(&layers(deep, Layer::default()), None).unwrap_err();
    assert!(codes(&err).contains(&"profile.extends_depth"));

    let own = layer(&[("a", extending("a"))], None);
    let err = resolve(&layers(own, Layer::default()), None).unwrap_err();
    assert_eq!(codes(&err), ["profile.extends_cycle"]);

    let missing = layer(&[("a", extending("nope"))], None);
    let err = resolve(&layers(missing, Layer::default()), None).unwrap_err();
    assert_eq!(codes(&err), ["profile.extends_unknown"]);
}

#[test]
fn a_bad_or_unknown_name_is_refused_with_its_own_code() {
    let hall = layer(&[("dev", ProfileDef::default())], None);
    let l = layers(hall, Layer::default());
    assert_eq!(
        codes(&resolve(&l, Some("Dev!")).unwrap_err()),
        ["profile.invalid_name"]
    );
    assert_eq!(
        codes(&resolve(&l, Some("nope")).unwrap_err()),
        ["profile.unknown"]
    );
    assert_eq!(
        codes(&resolve(&l, Some("")).unwrap_err()),
        ["profile.invalid_name"]
    );
    assert!(valid_name("a-b_9") && !valid_name("9a") && !valid_name(&"a".repeat(33)));
}

#[test]
fn all_cannot_be_defined() {
    let hall = layer(&[("all", ProfileDef::default())], None);
    let err = resolve(&layers(hall, Layer::default()), None).unwrap_err();
    assert_eq!(codes(&err), ["profile.reserved"]);
}

#[test]
fn an_unknown_ivar_tool_group_is_refused() {
    let hall = layer(
        &[(
            "dev",
            ProfileDef {
                ivar_tools: Some(vec!["graph".into(), "bogus".into()]),
                ..ProfileDef::default()
            },
        )],
        None,
    );
    let err = resolve(&layers(hall, Layer::default()), None).unwrap_err();
    assert_eq!(codes(&err), ["profile.unknown_ivar_tools"]);
}

fn sources(selection: Selection) -> ProfileDef {
    ProfileDef {
        sources: Some(selection),
        ..ProfileDef::default()
    }
}

#[test]
fn no_layer_can_drop_policy() {
    // An allow-list that names nothing still admits policy.
    let hall = layer(&[("dev", sources(allow(&["AGENTS.md"])))], None);
    let resolved = resolve(&layers(hall, Layer::default()), Some("dev")).unwrap();
    assert!(resolved.admits_source("rules.md", SourceClass::Policy));
    assert!(!resolved.admits_source("notes.md", SourceClass::Instruction));
    assert!(resolved.admits_source("AGENTS.md", SourceClass::Instruction));

    // A deny-list may not name the class, in the hall or in the local layer.
    let drops = sources(deny(&["class:policy"]));
    let hall = layer(&[("dev", drops.clone())], None);
    let err = resolve(&layers(hall, Layer::default()), Some("dev")).unwrap_err();
    assert_eq!(codes(&err), ["profile.drops_policy"]);
    let local = layer(&[("mine", drops)], None);
    let err = resolve(&layers(Layer::default(), local), Some("mine")).unwrap_err();
    assert_eq!(codes(&err), ["profile.drops_policy"]);

    // Narrowing a hall profile locally cannot drop it either.
    let hall = layer(&[("dev", sources(deny(&["x.md"])))], None);
    let local = layer(&[("dev", sources(deny(&["class:policy"])))], None);
    assert!(resolve(&layers(hall, local), Some("dev")).is_err());

    // A deny-list never cuts a protected source, even when it names its id.
    let hall = layer(&[("dev", sources(deny(&["class:instruction"])))], None);
    let resolved = resolve(&layers(hall, Layer::default()), Some("dev")).unwrap();
    assert!(resolved.admits_source("rules.md", SourceClass::Policy));
}

#[test]
fn what_the_hall_does_not_have_is_reported_before_the_session_starts() {
    let hall = layer(
        &[(
            "dev",
            ProfileDef {
                skills: Some(allow(&["real", "ghost"])),
                sources: Some(deny(&["ghost.md", "class:memory", "rules.md"])),
                mcp: Some(BTreeMap::from([("nope".to_owned(), deny(&["t"]))])),
                ..ProfileDef::default()
            },
        )],
        None,
    );
    let resolved = resolve(&layers(hall, Layer::default()), Some("dev")).unwrap();
    let world = World {
        skills: ["real".to_owned()].into(),
        sources: BTreeMap::from([("rules.md".to_owned(), SourceClass::Policy)]),
        servers: ["ivar".to_owned()].into(),
    };
    let problems = check_known(&resolved, &world);
    let mut got = codes(&problems);
    got.sort_unstable();
    assert_eq!(
        got,
        [
            "profile.drops_policy",
            "profile.unknown_server",
            "profile.unknown_skill",
            "profile.unknown_source",
        ]
    );
}

#[test]
fn an_allow_list_naming_a_policy_source_is_refused_too() {
    let hall = layer(&[("dev", sources(allow(&["rules.md"])))], None);
    let resolved = resolve(&layers(hall, Layer::default()), Some("dev")).unwrap();
    let world = World {
        sources: BTreeMap::from([("rules.md".to_owned(), SourceClass::Policy)]),
        ..World::default()
    };
    assert_eq!(
        codes(&check_known(&resolved, &world)),
        ["profile.drops_policy"]
    );
}

#[test]
fn resolution_is_deterministic_whatever_the_order_of_a_list() {
    let make = |names: &[&str]| {
        let hall = layer(&[("dev", skills(allow(names)))], None);
        resolve(&layers(hall, Layer::default()), Some("dev")).unwrap()
    };
    let a = make(&["b", "a", "a"]);
    let b = make(&["a", "b"]);
    assert_eq!(a.hash, b.hash);
    assert_ne!(a.hash, make(&["a"]).hash);
    assert_ne!(a.hash, resolve(&Layers::default(), None).unwrap().hash);
}

#[test]
fn the_hash_ignores_where_a_setting_came_from() {
    let hall = layer(&[("dev", skills(allow(&["a"])))], None);
    let local = layer(&[("dev", skills(allow(&["a"])))], None);
    let from_hall = resolve(&layers(hall.clone(), Layer::default()), Some("dev")).unwrap();
    let narrowed = resolve(&layers(hall, local), Some("dev")).unwrap();
    assert_eq!(from_hall.hash, narrowed.hash);
    assert_ne!(
        from_hall.settings()[0].origin,
        narrowed.settings()[0].origin
    );
}
