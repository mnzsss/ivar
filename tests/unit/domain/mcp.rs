#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;

fn stdio_server() -> McpServerDef {
    McpServerDef::new("docs", "local")
        .command("npx")
        .args(vec!["-y".to_owned(), "@acme/docs-mcp".to_owned()])
}

// -- construction --------------------------------------------------------

#[test]
fn a_fresh_definition_carries_only_name_and_type() {
    let def = McpServerDef::new("docs", "local");

    assert_eq!(def.name, "docs");
    assert_eq!(def.type_, "local");
    assert_eq!(def.command, None);
    assert_eq!(def.args, None);
    assert_eq!(def.url, None);
    assert_eq!(def.env, None);
    assert_eq!(def.oauth, None);
}

#[test]
fn the_setters_fill_the_optional_halves() {
    let def = stdio_server().env(BTreeMap::from([(
        "TOKEN".to_owned(),
        "{env:TOKEN}".to_owned(),
    )]));

    assert_eq!(def.command.as_deref(), Some("npx"));
    assert_eq!(
        def.args,
        Some(vec!["-y".to_owned(), "@acme/docs-mcp".to_owned()])
    );
    assert_eq!(def.url, None);
    assert_eq!(
        def.env.unwrap().get("TOKEN").map(String::as_str),
        Some("{env:TOKEN}")
    );
}

// -- serde: `type` is the wire name, absent halves stay absent -----------

#[test]
fn the_transport_serialises_under_the_key_type() {
    let def = stdio_server();

    let rendered = serde_json::to_value(&def).unwrap();
    assert_eq!(rendered["type"], "local");
    assert!(
        rendered.get("command").is_some(),
        "command must be present when set"
    );
    assert!(
        rendered.get("url").is_none(),
        "absent fields must not appear in the JSON"
    );
}

#[test]
fn a_stdio_definition_round_trips_through_serde() {
    let def = stdio_server();

    let parsed: McpServerDef = serde_json::from_value(serde_json::to_value(&def).unwrap()).unwrap();

    assert_eq!(parsed, def);
}

#[test]
fn a_remote_definition_round_trips_with_a_url() {
    let def = McpServerDef::new("sentry", "http").url("https://mcp.example.com/mcp");

    let parsed: McpServerDef = serde_json::from_value(serde_json::to_value(&def).unwrap()).unwrap();

    assert_eq!(parsed, def);
    assert_eq!(parsed.url.as_deref(), Some("https://mcp.example.com/mcp"));
}

#[test]
fn an_unknown_field_in_a_definition_is_refused() {
    let raw = r#"{"name":"docs","type":"local","command":"npx","bogus":true}"#;
    assert!(serde_json::from_str::<McpServerDef>(raw).is_err());
}

// -- oauth: absent by default, a reference to a secret never the value ----

#[test]
fn a_definition_with_no_oauth_omits_the_key_entirely() {
    let def = stdio_server();

    let rendered = serde_json::to_value(&def).unwrap();
    assert!(
        rendered.get("oauth").is_none(),
        "a server with no oauth must not even carry the key"
    );
}

#[test]
fn a_definition_with_oauth_round_trips_and_carries_only_id_and_env_name() {
    let def = McpServerDef::new("figma", "http")
        .url("https://mcp.figma.com/mcp")
        .oauth(McpOauth::new("client-123", "IVAR_MCP_ACME_FIGMA_SECRET"));

    let rendered = serde_json::to_value(&def).unwrap();
    assert_eq!(rendered["oauth"]["client_id"], "client-123");
    assert_eq!(
        rendered["oauth"]["client_secret_env"],
        "IVAR_MCP_ACME_FIGMA_SECRET"
    );
    // No key on the wire could ever hold a secret value — the struct simply
    // has no field for one.
    assert_eq!(rendered["oauth"].as_object().unwrap().len(), 2);

    let parsed: McpServerDef = serde_json::from_value(rendered).unwrap();
    assert_eq!(parsed, def);
}

#[test]
fn a_definition_with_oauth_round_trips_token_url_and_resource_when_present() {
    let oauth_full = McpOauth::new("client-123", "IVAR_MCP_ACME_FIGMA_SECRET")
        .token_url("https://www.figma.com/oauth/token")
        .resource("https://api.figma.com");
    let def = McpServerDef::new("figma", "http")
        .url("https://mcp.figma.com/mcp")
        .oauth(oauth_full.clone());

    let rendered = serde_json::to_value(&def).unwrap();
    assert_eq!(rendered["oauth"]["client_id"], "client-123");
    assert_eq!(
        rendered["oauth"]["client_secret_env"],
        "IVAR_MCP_ACME_FIGMA_SECRET"
    );
    assert_eq!(
        rendered["oauth"]["token_url"],
        "https://www.figma.com/oauth/token"
    );
    assert_eq!(rendered["oauth"]["resource"], "https://api.figma.com");
    assert_eq!(rendered["oauth"].as_object().unwrap().len(), 4);

    let parsed: McpServerDef = serde_json::from_value(rendered).unwrap();
    assert_eq!(parsed, def);
}

#[test]
fn an_oauth_without_optional_fields_serialises_to_v3_shape_byte_for_byte() {
    let oauth_v3 = McpOauth::new("client-123", "IVAR_MCP_ACME_FIGMA_SECRET");
    let def = McpServerDef::new("figma", "http")
        .url("https://mcp.figma.com/mcp")
        .oauth(oauth_v3);

    let rendered = serde_json::to_value(&def).unwrap();
    assert_eq!(rendered["oauth"].as_object().unwrap().len(), 2);
    assert!(rendered["oauth"].get("token_url").is_none());
    assert!(rendered["oauth"].get("resource").is_none());
}

#[test]
fn an_unknown_field_on_oauth_is_refused() {
    let raw = r#"{"name":"figma","type":"sse","url":"https://mcp.figma.com/mcp","oauth":{"client_id":"x","client_secret_env":"Y","client_secret":"leaked"}}"#;
    assert!(serde_json::from_str::<McpServerDef>(raw).is_err());
}

// -- materialised_name: the provider-boundary form, never a mutation -----

#[test]
fn materialised_name_prefixes_the_hall_and_leaves_name_untouched() {
    let def = McpServerDef::new("figma", "http").url("https://mcp.figma.com/mcp");
    let hall = HallName::new("acme").unwrap();

    assert_eq!(def.materialised_name(&hall), "acme-figma");
    assert_eq!(def.name, "figma");
}

#[test]
fn hall_mcp_allowlist_is_hall_qualified_sorted_and_deduplicated() {
    let hall = HallName::new("acme").unwrap();
    let servers = vec![
        McpServerDef::new("graph", "local").command("ivar"),
        McpServerDef::new("docs", "http").url("https://docs.example/mcp"),
        McpServerDef::new("docs", "http").url("https://docs.example/mcp"),
    ];

    assert_eq!(
        hall_mcp_allowlist(&hall, &servers),
        ["acme-docs", "acme-graph"]
    );
}

#[test]
fn validation_fails_for_args_without_command_on_local() {
    let def = McpServerDef::new("test", "local").args(vec!["arg".to_owned()]);
    assert_eq!(
        def.validate(),
        Err(McpValidationError::ArgsWithoutCommandForLocal)
    );
}

#[test]
fn validation_fails_for_args_on_http() {
    let def = McpServerDef::new("test", "http")
        .url("https://mcp.com")
        .args(vec!["arg".to_owned()]);
    assert_eq!(
        def.validate(),
        Err(McpValidationError::ArgsNotSupportedForHttp)
    );
}

#[test]
fn the_args_without_command_variant_displays_a_user_friendly_message() {
    let err = McpValidationError::ArgsWithoutCommandForLocal;
    assert_eq!(
        err.to_string(),
        "using `local` transport with `args` must also have a `command`"
    );
}

#[test]
fn a_public_client_carries_no_secret_env_name() {
    let def = McpServerDef::new("linear", "http")
        .url("https://mcp.linear.app/mcp")
        .oauth(McpOauth::public("Uk1eiX5O6ndVHwo_"));

    let rendered = serde_json::to_value(&def).unwrap();
    assert_eq!(rendered["oauth"]["client_id"], "Uk1eiX5O6ndVHwo_");
    assert!(
        rendered["oauth"]
            .as_object()
            .unwrap()
            .get("client_secret_env")
            .is_none(),
        "a public client must not carry the key at all"
    );

    let parsed: McpServerDef = serde_json::from_value(rendered).unwrap();
    assert_eq!(parsed, def);
}

// -- CredentialState & AuthRequirement ------------------------------------

#[test]
fn credential_state_serde_uses_kebab_case() {
    assert_eq!(
        serde_json::to_string(&CredentialState::NotApplicable).unwrap(),
        "\"not-applicable\""
    );
    assert_eq!(
        serde_json::to_string(&CredentialState::NotRequired).unwrap(),
        "\"not-required\""
    );
    assert_eq!(
        serde_json::to_string(&CredentialState::Authenticated).unwrap(),
        "\"authenticated\""
    );
    assert_eq!(
        serde_json::to_string(&CredentialState::Expired).unwrap(),
        "\"expired\""
    );
    assert_eq!(
        serde_json::to_string(&CredentialState::Missing).unwrap(),
        "\"missing\""
    );
    assert_eq!(
        serde_json::to_string(&CredentialState::Unknown).unwrap(),
        "\"unknown\""
    );
}
#[test]
fn credential_state_as_str_matches_serde_output_for_every_variant() {
    let variants = [
        CredentialState::NotApplicable,
        CredentialState::NotRequired,
        CredentialState::Authenticated,
        CredentialState::Expired,
        CredentialState::Missing,
        CredentialState::Unknown,
    ];

    for variant in variants {
        let serde_json_str = match serde_json::to_string(&variant) {
            Ok(s) => s,
            Err(e) => panic!("failed to serialize CredentialState: {e}"),
        };
        let expected_json = format!("\"{}\"", variant.as_str());
        assert_eq!(serde_json_str, expected_json);
        assert_eq!(variant.to_string(), variant.as_str());
    }
}

#[test]
fn credential_state_needs_attention() {
    assert!(!CredentialState::NotApplicable.needs_attention());
    assert!(!CredentialState::NotRequired.needs_attention());
    assert!(!CredentialState::Authenticated.needs_attention());
    assert!(CredentialState::Expired.needs_attention());
    assert!(CredentialState::Missing.needs_attention());
    assert!(CredentialState::Unknown.needs_attention());
}

#[test]
fn server_def_auth_requirement_classification() {
    let local = McpServerDef::new("docs", "local").command("npx");
    assert_eq!(local.auth_requirement(), AuthRequirement::NotApplicable);

    let http_no_oauth = McpServerDef::new("sentry", "http").url("https://sentry.io/mcp");
    assert_eq!(
        http_no_oauth.auth_requirement(),
        AuthRequirement::NotRequired
    );

    let http_with_oauth = McpServerDef::new("figma", "http")
        .url("https://mcp.figma.com/mcp")
        .oauth(McpOauth::public("client-123"));
    assert_eq!(
        http_with_oauth.auth_requirement(),
        AuthRequirement::Required
    );
}

#[test]
fn an_http_server_marked_oauth_requires_auth_without_a_client_registration() {
    let marked = McpServerDef::new("prisda", "http")
        .url("https://mcp.prisda.test/mcp")
        .auth(McpAuth::Oauth);
    assert!(marked.oauth.is_none());
    assert_eq!(marked.auth_requirement(), AuthRequirement::Required);

    let unmarked = McpServerDef::new("context7", "http").url("https://mcp.context7.com/mcp");
    assert_eq!(unmarked.auth_requirement(), AuthRequirement::NotRequired);

    let local = McpServerDef::new("docs", "local").command("npx");
    assert_eq!(local.auth_requirement(), AuthRequirement::NotApplicable);
}

#[test]
fn auth_round_trips_through_serde_and_is_absent_when_none() {
    let plain = McpServerDef::new("sentry", "http").url("https://sentry.io/mcp");
    let rendered = serde_json::to_value(&plain).unwrap();
    assert!(rendered.get("auth").is_none(), "{rendered}");

    let marked = plain.auth(McpAuth::Oauth);
    let rendered = serde_json::to_value(&marked).unwrap();
    assert_eq!(rendered["auth"], serde_json::json!("oauth"));
    let parsed: McpServerDef = serde_json::from_value(rendered).unwrap();
    assert_eq!(parsed, marked);
}

#[test]
fn an_unknown_auth_scheme_is_rejected() {
    let raw = r#"{"name":"x","type":"http","url":"https://x.test/mcp","auth":"basic"}"#;
    assert!(serde_json::from_str::<McpServerDef>(raw).is_err());
}

// -- presets -------------------------------------------------------------

#[test]
fn mcp_preset_resolves_known_presets() {
    let figma = mcp_preset("figma").expect("figma preset must exist");
    assert_eq!(figma.name, "figma");
    assert_eq!(figma.url, "https://mcp.figma.com/mcp");

    let linear = mcp_preset("linear").expect("linear preset must exist");
    assert_eq!(linear.name, "linear");
    assert_eq!(linear.url, "https://mcp.linear.app/mcp");

    let slack = mcp_preset("slack").expect("slack preset must exist");
    assert_eq!(slack.url, "https://mcp.slack.com/mcp");
}

#[test]
fn mcp_preset_returns_none_for_unknown_preset() {
    assert!(mcp_preset("discord").is_none());
    assert!(mcp_preset("").is_none());
}

#[test]
fn mcp_presets_constant_contains_valid_http_definitions() {
    for preset in MCP_PRESETS {
        let def = McpServerDef::new(preset.name, "http").url(preset.url);
        assert!(
            def.validate().is_ok(),
            "preset `{}` url `{}` failed validation",
            preset.name,
            preset.url
        );
    }
}

// -- proxied -------------------------------------------------------------

#[test]
fn a_url_server_with_an_oauth_block_is_proxied() {
    let def = McpServerDef::new("linear", "http")
        .url("https://mcp.linear.app/mcp")
        .oauth(McpOauth::public("client"));

    assert!(def.is_proxied());
}

#[test]
fn a_url_server_without_an_oauth_block_is_not_proxied() {
    let def = McpServerDef::new("slack", "http")
        .url("https://mcp.slack.com/mcp")
        .auth(McpAuth::Oauth);

    assert!(!def.is_proxied());
}

#[test]
fn a_local_server_with_an_oauth_block_is_not_proxied() {
    let def = stdio_server().oauth(McpOauth::public("client"));

    assert!(!def.is_proxied());
}

// -- proxy entry ----------------------------------------------------------

#[test]
fn a_proxy_entry_is_a_valid_local_definition_under_the_same_name() {
    let server = McpServerDef::new("team docs", "http")
        .url("https://mcp.example.com/mcp")
        .auth(McpAuth::Oauth)
        .oauth(McpOauth::public("cid"));

    let entry = server.proxy_entry();

    assert_eq!(
        entry,
        McpServerDef::new("team docs", "local")
            .command("ivar")
            .args(vec![
                "mcp".to_owned(),
                "proxy".to_owned(),
                "team docs".to_owned(),
            ])
    );
    entry.validate().unwrap();
}
