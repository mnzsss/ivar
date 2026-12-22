//! MCP catalogs measured from a live server on request.

use super::*;

const CATALOG_SECRET: &str = "private-mcp-secret-value";

fn fake_catalog(
    _: &Layout,
    server: &crate::domain::mcp::McpServerDef,
    env: &[(String, String)],
    _: Option<&str>,
    timeout: std::time::Duration,
) -> Result<Vec<serde_json::Value>, crate::infra::mcp_catalog::Error> {
    use crate::infra::mcp_catalog::Error;

    assert_eq!(timeout, std::time::Duration::from_secs(5));
    match server.name.as_str() {
        "ready" => {
            assert_eq!(env, [("API_TOKEN".to_owned(), CATALOG_SECRET.to_owned())]);
            Ok(vec![fake_tool()])
        }
        "slow" => Err(Error::Timeout),
        "broken" => Err(Error::Failed),
        name => panic!("unexpected transport call for {name}"),
    }
}

fn fake_tool() -> serde_json::Value {
    serde_json::json!({
        "name": "lookup",
        "description": CATALOG_SECRET,
        "inputSchema": { "type": "object" }
    })
}

fn no_catalog_connection(
    _: &Layout,
    _: &crate::domain::mcp::McpServerDef,
    _: &[(String, String)],
    _: Option<&str>,
    _: std::time::Duration,
) -> Result<Vec<serde_json::Value>, crate::infra::mcp_catalog::Error> {
    panic!("static inventory connected to an MCP server")
}

#[test]
fn mcp_catalogs_are_measured_only_on_request_and_export_safe_evidence() {
    use crate::domain::mcp::McpServerDef;
    use crate::store::manifest::Manifest;
    use crate::store::mcp_secrets::McpSecrets;

    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let mut ready = McpServerDef::new("ready", "local").command("unused");
    ready.env = Some([("API_TOKEN".to_owned(), "CATALOG_TOKEN".to_owned())].into());
    let manifest = Manifest::read(&layout)
        .unwrap()
        .unwrap()
        .with_mcp_servers(vec![
            ready,
            McpServerDef::new("slow", "local").command("unused"),
            McpServerDef::new("broken", "http").url("https://example.invalid/mcp"),
        ])
        .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    McpSecrets::set_and_write(&layout, "CATALOG_TOKEN", CATALOG_SECRET).unwrap();
    write(
        &root.join(".mcp.json"),
        &format!(r#"{{"mcpServers":{{"ready":{{"env":{{"API_TOKEN":"{CATALOG_SECRET}"}}}}}}}}"#),
    );
    let ctx = Ctx::new(root);
    let mut input = InspectInput {
        class: Some("tool_schema".to_owned()),
        hall_only: true,
        ..InspectInput::default()
    };
    let static_report =
        crate::action::context::inspect::inspect_with(&ctx, &input, no_catalog_connection)
            .unwrap()
            .value;
    assert_eq!(static_report.sources.len(), 3);
    assert!(static_report.findings.is_empty());
    assert!(static_report.sources.iter().all(|source| {
        source.bytes.is_none()
            && source.tokens.is_none()
            && source.observability.starts_with("unknown")
    }));
    assert_eq!(static_report.by_class[0].unknown_sources, 3);
    assert!(
        !serde_json::to_string(&static_report)
            .unwrap()
            .contains(CATALOG_SECRET)
    );

    input.live_mcp = true;
    let live = crate::action::context::inspect::inspect_with(&ctx, &input, fake_catalog)
        .unwrap()
        .value;
    let ready = live
        .sources
        .iter()
        .find(|source| source.origin == "ready")
        .unwrap();
    let expected_bytes = fake_tool().to_string().len() as u64;
    assert_eq!(ready.bytes, Some(expected_bytes));
    let evidence = ready.mcp.as_ref().unwrap();
    assert_eq!(evidence.secret_keys, ["API_TOKEN"]);
    let tools = evidence.tools.as_ref().unwrap();
    assert_eq!(tools[0].name, "lookup");
    assert_eq!(tools[0].schema_bytes, expected_bytes);
    assert_eq!(live.by_class[0].unknown_sources, 2);
    assert_eq!(live.by_class[0].bytes, expected_bytes);
    assert!(live.partial);
    for server in ["slow", "broken"] {
        let source = live
            .sources
            .iter()
            .find(|source| source.origin == server)
            .unwrap();
        assert!(source.bytes.is_none() && source.tokens.is_none());
        assert!(live.findings.iter().any(|finding| {
            finding.subject == source.id && finding.code == "context.measurement_gap"
        }));
    }
    let json = serde_json::to_string(&live).unwrap();
    let mut human = Vec::new();
    live.write_human(&mut human).unwrap();
    let human = String::from_utf8(human).unwrap();
    assert!(human.contains("MCP catalog request timed out"));
    assert!(human.contains("MCP catalog unavailable"));
    assert!(!json.contains(CATALOG_SECRET) && !human.contains(CATALOG_SECRET));
}

#[test]
fn invalid_mcp_config_omits_the_rejected_url() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let text = std::fs::read_to_string(layout.manifest()).unwrap();
    let mut manifest: serde_json::Value = serde_json::from_str(&text).unwrap();
    manifest["mcp"] = serde_json::json!([
        {"name": "invalid", "type": "http", "url": format!("invalid://{CATALOG_SECRET}")}
    ]);
    write(&layout.manifest(), &manifest.to_string());

    let failure = inspect(&Ctx::new(root), &InspectInput::default()).unwrap_err();
    assert_eq!(failure.code, "manifest.invalid_mcp_definition");
    assert!(
        !serde_json::to_string(&failure)
            .unwrap()
            .contains(CATALOG_SECRET)
    );
}

fn many_tools(
    _: &Layout,
    _: &crate::domain::mcp::McpServerDef,
    _: &[(String, String)],
    _: Option<&str>,
    _: std::time::Duration,
) -> Result<Vec<serde_json::Value>, crate::infra::mcp_catalog::Error> {
    let tool = |name: &str, pad: usize| {
        serde_json::json!({
            "name": name,
            "description": "x".repeat(pad),
            "inputSchema": { "type": "object" }
        })
    };
    Ok(vec![
        tool("a", 1),
        tool("big", 900),
        tool("c", 5),
        tool("mid", 300),
        tool("huge", 2000),
    ])
}

#[test]
fn a_live_catalog_yields_a_filter_suggestion_with_measured_bytes_and_applies_nothing() {
    use crate::domain::mcp::McpServerDef;
    use crate::store::manifest::Manifest;

    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout)
        .unwrap()
        .unwrap()
        .with_mcp_servers(vec![McpServerDef::new("docs", "local").command("unused")])
        .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    let ctx = Ctx::new(root);
    let input = InspectInput {
        class: Some("tool_schema".to_owned()),
        hall_only: true,
        live_mcp: true,
        ..InspectInput::default()
    };
    let report = crate::action::context::inspect::inspect_with(&ctx, &input, many_tools)
        .unwrap()
        .value;

    let suggestion = &report.suggestions[0];
    let named: Vec<&str> = suggestion.tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(named, ["huge", "big", "mid"]);
    assert!(suggestion.tools[0].schema_bytes > 2000);
    let mut human = Vec::new();
    report.write_human(&mut human).unwrap();
    let human = String::from_utf8(human).unwrap();
    assert!(human.contains("none applied"), "{human}");
    assert!(human.contains("not a permission"), "{human}");
    // The manifest is untouched: nothing is hidden until the user accepts.
    let after = Manifest::read(&layout).unwrap().unwrap();
    assert!(after.mcp_servers().iter().all(|s| s.tools.is_none()));
}
