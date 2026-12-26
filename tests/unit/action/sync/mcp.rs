use super::*;

// -- providers -------------------------------------------------------------

#[test]
fn a_disabled_providers_alias_entry_is_removed_entirely() {
    let (_guard, root) = hall_with(&[]);
    let ctx = Ctx::new(root.clone());
    // A stale regular AGENTS.md from when the hall did list OpenCode — with
    // the user's own text inside it. The disabled-provider rule removes the
    // whole entry, including a regular file; it never removes HALL.md.
    fs::write_text(
        &root.join("AGENTS.md"),
        &format!(
            "{}\nstale\n{}\n\n# House rules\n",
            config::MANAGED_START,
            config::MANAGED_END
        ),
    )
    .unwrap();

    let report = sync(&ctx, &SyncInput::default()).unwrap();

    assert_eq!(
        entry(&report.value, "providers", "AGENTS.md alias").change,
        Change::Removed
    );
    assert!(
        !fs::exists(&root.join("AGENTS.md")).unwrap(),
        "a disabled provider's alias path is entirely ivar-managed"
    );
    assert!(fs::is_file(&root.join("HALL.md")).unwrap());
}

#[test]
fn a_provider_the_hall_does_not_list_and_never_did_is_unchanged() {
    let (_guard, root) = hall_with(&[]);
    let ctx = Ctx::new(root.clone());

    let report = sync(&ctx, &SyncInput::default()).unwrap();

    assert_eq!(
        entry(&report.value, "providers", "AGENTS.md alias").change,
        Change::Unchanged
    );
    assert!(!fs::exists(&root.join("AGENTS.md")).unwrap());
}

// -- MCP config -----------------------------------------------------------

#[test]
fn sync_materialises_the_mcp_config_at_the_hall_root() {
    let (_guard, root) = hall_with(&[]);
    let ctx = Ctx::new(root.clone());

    let report = sync(&ctx, &SyncInput::default()).unwrap();

    assert!(report.is_clean());
    assert_eq!(
        entry(&report.value, "claude-code", ".mcp.json MCP config").change,
        Change::Created
    );
    let on_disk = fs::read_text(&root.join(".mcp.json")).unwrap().unwrap();
    // Valid JSON, matching the empty-server v1 shape.
    let parsed: serde_json::Value = serde_json::from_str(&on_disk).unwrap();
    assert_eq!(parsed, serde_json::json!({ "mcpServers": {} }));
}

/// `sync` runs after every `git pull`; the second run must leave the MCP
/// config byte-identical too.
#[test]
fn the_mcp_config_is_unchanged_on_a_second_sync() {
    let (_guard, root) = hall_with(&[]);
    let ctx = Ctx::new(root.clone());
    sync(&ctx, &SyncInput::default()).unwrap();
    let before = fs::read_bytes(&root.join(".mcp.json")).unwrap().unwrap();

    let report = sync(&ctx, &SyncInput::default()).unwrap();

    assert_eq!(
        entry(&report.value, "claude-code", ".mcp.json MCP config").change,
        Change::Unchanged
    );
    assert_eq!(
        fs::read_bytes(&root.join(".mcp.json")).unwrap().unwrap(),
        before
    );
}

#[test]
fn sync_materialises_the_opencode_config_when_opencode_is_available() {
    let (_guard, root) = hall_with(&[]);
    let layout = Layout::at(root.clone());
    let manifest = Manifest::new(
        HallName::new("acme").unwrap(),
        Providers::new(
            vec![Provider::ClaudeCode, Provider::OpenCode],
            Provider::ClaudeCode,
        ),
        vec![],
    )
    .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    let ctx = Ctx::new(root.clone());

    let report = sync(&ctx, &SyncInput::default()).unwrap();

    assert_eq!(
        entry(&report.value, "opencode", "opencode.json MCP config").change,
        Change::Created
    );
    let on_disk = fs::read_text(&root.join("opencode.json")).unwrap().unwrap();
    assert!(on_disk.contains("$schema"), "was: {on_disk}");
    assert!(on_disk.contains("\"mcp\": {}"), "was: {on_disk}");
}

#[test]
fn sync_strips_a_stale_mcp_config_for_a_provider_the_hall_dropped() {
    let (_guard, root) = hall_with(&[]);
    // A stale opencode.json from when the hall did list OpenCode — carrying
    // a user key that must survive the strip.
    fs::write_text(
        &root.join("opencode.json"),
        &serde_json::json!({
            "$schema": "https://opencode.ai/config.json",
            "model": "anthropic/claude-sonnet-4-5",
            "mcp": { "acme-stale": { "type": "local", "command": ["ivar"] } },
        })
        .to_string(),
    )
    .unwrap();
    let ctx = Ctx::new(root.clone());

    let report = sync(&ctx, &SyncInput::default()).unwrap();

    assert_eq!(
        entry(&report.value, "opencode", "opencode.json MCP config").change,
        Change::Removed
    );
    let on_disk = fs::read_text(&root.join("opencode.json")).unwrap().unwrap();
    assert!(on_disk.contains("claude-sonnet-4-5"), "was: {on_disk}");
    assert!(!on_disk.contains("acme-stale"), "was: {on_disk}");
}

#[test]
fn sync_writes_declared_servers_into_the_config() {
    let (_guard, root) = hall_with(&[]);
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let manifest = manifest
        .with_mcp_servers(vec![McpServerDef::new("docs", "local").command("npx")])
        .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    let ctx = Ctx::new(root.clone());

    let report = sync(&ctx, &SyncInput::default()).unwrap();

    assert!(report.is_clean());
    let on_disk = fs::read_text(&root.join(".mcp.json")).unwrap().unwrap();
    assert!(on_disk.contains("\"acme-docs\""), "was: {on_disk}");
    // The command stays in `ivar.json`; the provider runs the proxy.
    assert!(!on_disk.contains("\"npx\""), "was: {on_disk}");
}

#[test]
fn sync_with_omp_available_writes_every_provider_mcp_document() {
    let (_guard, root) = hall_with_all_providers();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let manifest = manifest
        .with_mcp_servers(vec![McpServerDef::new("docs", "local").command("npx")])
        .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    let ctx = Ctx::new(root.clone());

    let report = sync(&ctx, &SyncInput::default()).unwrap();

    assert!(report.is_clean());
    let on_disk = fs::read_text(&root.join(".mcp.json")).unwrap().unwrap();
    assert!(on_disk.contains("\"acme-docs\""), "was: {on_disk}");

    let omp_doc = fs::read_text(&root.join(".omp/mcp.json")).unwrap().unwrap();
    assert!(omp_doc.contains("\"acme-docs\""), "was: {omp_doc}");
    let parsed: serde_json::Value = serde_json::from_str(&omp_doc).unwrap();
    assert!(
        parsed.get("mcpServers").is_some(),
        "OMP's document hangs servers off `mcpServers`: {omp_doc}"
    );
}

#[test]
fn sync_reports_a_malformed_omp_mcp_document_instead_of_silently_skipping_it() {
    let (_guard, root) = hall_with_all_providers();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let manifest = manifest
        .with_mcp_servers(vec![McpServerDef::new("docs", "local").command("npx")])
        .unwrap();
    Manifest::write(&layout, &manifest).unwrap();

    // A root-level array is the shape `materialise_mcp` refuses.
    let omp_mcp = root.join(".omp/mcp.json");
    fs::ensure_dir(omp_mcp.parent().unwrap()).unwrap();
    fs::write_text(&omp_mcp, "[\"not an object\"]").unwrap();

    let ctx = Ctx::new(root.clone());
    let report = sync(&ctx, &SyncInput::default()).unwrap();

    assert!(
        !report.is_clean(),
        "a malformed document must not report clean"
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.code == "sync.step_failed" && w.what.contains("is not a JSON object")),
        "warnings were: {:?}",
        report.warnings
    );
}

#[test]
fn sync_removes_the_omp_mcp_document_when_omp_leaves_the_hall() {
    let (_guard, root) = hall_with_all_providers();
    let layout = Layout::at(root.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let manifest = manifest
        .with_mcp_servers(vec![McpServerDef::new("docs", "local").command("npx")])
        .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    let ctx = Ctx::new(root.clone());
    sync(&ctx, &SyncInput::default()).unwrap();
    assert!(fs::exists(&root.join(".omp/mcp.json")).unwrap());

    // Drop OMP from the hall; its document must go the way `remove_mcp`
    // takes the other providers' documents.
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let manifest = manifest
        .with_providers(Providers::new(
            vec![Provider::ClaudeCode, Provider::OpenCode],
            Provider::ClaudeCode,
        ))
        .unwrap();
    Manifest::write(&layout, &manifest).unwrap();

    sync(&ctx, &SyncInput::default()).unwrap();
    assert!(
        !fs::exists(&root.join(".omp/mcp.json")).unwrap(),
        "a provider the hall no longer lists keeps no MCP document"
    );
}

fn old_server() -> McpServerDef {
    McpServerDef::new("old", "http").url("https://old.example/mcp")
}

#[test]
fn sync_moves_omp_servers_out_of_the_legacy_root_mcp_json() {
    let (_guard, root) = hall_with_all_providers();
    declare(&Layout::at(root.clone()), vec![old_server()]);
    fs::write_text(
        &root.join("mcp.json"),
        r#"{"mcpServers":{"acme-old":{"type":"http","url":"https://old.example/mcp"}}}"#,
    )
    .unwrap();
    let ctx = Ctx::new(root.clone());

    sync(&ctx, &SyncInput::default()).unwrap();

    assert!(
        !fs::exists(&root.join("mcp.json")).unwrap(),
        "a root mcp.json holding only this hall's servers is removed"
    );
    assert!(fs::exists(&root.join(".omp/mcp.json")).unwrap());
}

#[test]
fn sync_keeps_user_servers_in_the_legacy_root_mcp_json() {
    let (_guard, root) = hall_with_all_providers();
    declare(&Layout::at(root.clone()), vec![old_server()]);
    fs::write_text(
        &root.join("mcp.json"),
        r#"{"mcpServers":{"acme-old":{"type":"http","url":"https://old.example/mcp"},"mine":{"type":"http","url":"https://mine.example/mcp"}}}"#,
    )
    .unwrap();
    let ctx = Ctx::new(root.clone());

    sync(&ctx, &SyncInput::default()).unwrap();

    let parsed: serde_json::Value =
        serde_json::from_str(&fs::read_text(&root.join("mcp.json")).unwrap().unwrap()).unwrap();
    assert_eq!(
        parsed,
        serde_json::json!({
            "mcpServers": { "mine": { "type": "http", "url": "https://mine.example/mcp" } }
        }),
        "only this hall's servers leave the root mcp.json"
    );
}

#[test]
fn sync_keeps_unrelated_keys_in_the_legacy_root_mcp_json() {
    let (_guard, root) = hall_with_all_providers();
    declare(&Layout::at(root.clone()), vec![old_server()]);
    fs::write_text(
        &root.join("mcp.json"),
        r#"{"mcpServers":{"acme-old":{"type":"http","url":"https://old.example/mcp"}},"custom":true}"#,
    )
    .unwrap();
    let ctx = Ctx::new(root.clone());

    sync(&ctx, &SyncInput::default()).unwrap();

    let parsed: serde_json::Value =
        serde_json::from_str(&fs::read_text(&root.join("mcp.json")).unwrap().unwrap()).unwrap();
    assert_eq!(parsed, serde_json::json!({ "custom": true }));
}

/// The user's file: a server the hall does not declare, or a shape `ivar`
/// never wrote there.
#[test]
fn sync_leaves_a_root_mcp_json_with_nothing_of_ivars_alone() {
    for text in [
        r#"{"mcpServers":{"acme-mine":{"command":"mine-server"}}}"#,
        r#"{"mcpServers":["mine"]}"#,
    ] {
        let (_guard, root) = hall_with_all_providers();
        fs::write_text(&root.join("mcp.json"), text).unwrap();

        let report = sync(&Ctx::new(root.clone()), &SyncInput::default()).unwrap();

        assert!(report.is_clean(), "{:?}", report.warnings);
        let kept = fs::read_text(&root.join("mcp.json")).unwrap().unwrap();
        assert_eq!(kept, text);
    }
}

/// Neither sync nor the provider leaving touches the user's server, and a sync
/// with nothing to change writes nothing.
#[test]
fn sync_keeps_the_users_servers_when_a_provider_stays_and_when_it_leaves() {
    let (_guard, root) = hall_with_all_providers();
    let layout = Layout::at(root.clone());
    let ctx = Ctx::new(root.clone());
    declare(
        &layout,
        vec![McpServerDef::new("docs", "local").command("npx")],
    );
    sync(&ctx, &SyncInput::default()).unwrap();
    let mine = serde_json::json!({ "command": "mine-server" });
    let files = [
        (".mcp.json", "mcpServers"),
        ("opencode.json", "mcp"),
        (".omp/mcp.json", "mcpServers"),
    ];
    let read = |file: &str| -> serde_json::Value {
        serde_json::from_str(&fs::read_text(&root.join(file)).unwrap().unwrap()).unwrap()
    };
    for (file, key) in files {
        let mut doc = read(file);
        doc[key]["mine"] = mine.clone();
        crate::infra::json::write_canonical(&root.join(file), &doc).unwrap();
    }

    let report = sync(&ctx, &SyncInput::default()).unwrap();

    assert!(report.is_clean());
    for (file, key) in files {
        assert_eq!(read(file)[key]["mine"], mine, "{file}");
        assert!(read(file)[key]["acme-docs"].is_object(), "{file}");
    }
    assert_eq!(
        entry(&report.value, "claude-code", ".mcp.json MCP config").change,
        Change::Unchanged
    );

    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let manifest = manifest
        .with_providers(Providers::new(
            vec![Provider::ClaudeCode],
            Provider::ClaudeCode,
        ))
        .unwrap();
    Manifest::write(&layout, &manifest).unwrap();
    sync(&ctx, &SyncInput::default()).unwrap();

    for (file, key) in &files[1..] {
        assert_eq!(
            read(file)[*key],
            serde_json::json!({ "mine": mine }),
            "{file}"
        );
    }
}

/// A name the user already took is a warning for that provider, and its file
/// stays byte for byte; the other providers are still written.
#[test]
fn sync_warns_and_leaves_a_config_whose_server_name_is_taken() {
    let (_guard, root) = hall_with_all_providers();
    let layout = Layout::at(root.clone());
    declare(
        &layout,
        vec![McpServerDef::new("docs", "local").command("npx")],
    );
    let taken = r#"{"mcpServers":{"acme-docs":{"command":"mine-server"}}}"#;
    fs::write_text(&root.join(".mcp.json"), taken).unwrap();

    let report = sync(&Ctx::new(root.clone()), &SyncInput::default()).unwrap();

    assert_eq!(
        entry(&report.value, "claude-code", ".mcp.json MCP config").change,
        Change::Failed
    );
    assert!(
        report
            .warnings
            .iter()
            .any(|w| w.what.contains("acme-docs") && w.what.contains(".mcp.json")),
        "warnings were: {:?}",
        report.warnings
    );
    assert_eq!(
        fs::read_text(&root.join(".mcp.json")).unwrap().unwrap(),
        taken
    );
    assert!(fs::exists(&root.join(".omp/mcp.json")).unwrap());
}

// -- proxied servers --------------------------------------------------------

fn declare(layout: &Layout, servers: Vec<McpServerDef>) {
    let manifest = Manifest::read(layout).unwrap().unwrap();
    Manifest::write(layout, &manifest.with_mcp_servers(servers).unwrap()).unwrap();
}

fn linear_token(server_url: &str) -> crate::store::mcp_tokens::McpToken {
    crate::store::mcp_tokens::McpToken {
        server_url: server_url.to_owned(),
        token_endpoint: "https://mcp.linear.app/token".to_owned(),
        resource: None,
        client_id: "cid".to_owned(),
        client_secret: None,
        auth_mode: crate::infra::oauth::AuthMode::None,
        access_token: "access".to_owned(),
        refresh_token: Some("refresh".to_owned()),
        expires_at: None,
        account_label: None,
        login_id: None,
    }
}

/// A server that declares a login warns until the hall holds a token for it.
#[test]
fn sync_runs_a_login_server_through_the_proxy_and_warns_until_it_has_a_token() {
    let (_guard, root) = hall_with_all_providers();
    let layout = Layout::at(root.clone());
    let linear = McpServerDef::new("linear", "http")
        .url("https://mcp.linear.app/mcp")
        .oauth(crate::domain::mcp::McpOauth::public("cid"));
    let open = McpServerDef::new("open", "http").url("https://mcp.open.dev/mcp");
    let files = McpServerDef::new("files", "local").command("npx");
    let ctx = Ctx::new(root.clone());
    declare(&layout, vec![linear, open, files]);
    let report = sync(&ctx, &SyncInput::default()).unwrap();

    // One warning for the server, not one per provider, and none for the
    // servers that declare no login.
    let warned: Vec<(&str, &str)> = report
        .warnings
        .iter()
        .map(|w| (w.code, w.subject.as_str()))
        .collect();
    assert_eq!(warned, [("sync.mcp_login_needed", "linear")]);
    assert!(
        report.warnings[0].what.contains("ivar mcp auth linear"),
        "{}",
        report.warnings[0].what
    );
    let claude: serde_json::Value =
        serde_json::from_str(&fs::read_text(&root.join(".mcp.json")).unwrap().unwrap()).unwrap();
    assert_eq!(
        claude["mcpServers"]["acme-linear"],
        serde_json::json!({
            "type": "stdio",
            "command": "ivar",
            "args": ["mcp", "proxy", "linear"],
        })
    );
    let codex = fs::read_text(&root.join(".codex/config.toml"))
        .unwrap()
        .unwrap();
    assert!(!codex.contains("https://mcp.linear.app/mcp"), "{codex}");
    let settings = fs::read_text(&root.join(".claude/settings.json"))
        .unwrap()
        .unwrap();
    assert!(settings.contains("\"acme-linear\""), "{settings}");

    crate::store::mcp_tokens::write(
        &layout,
        "linear",
        &linear_token("https://mcp.linear.app/mcp"),
    )
    .unwrap();
    assert!(sync(&ctx, &SyncInput::default()).unwrap().is_clean());
}

/// `ivar.json` is shared through git: a token stored for the old URL is not a
/// login for the new one.
#[test]
fn sync_warns_for_a_token_stored_for_another_url() {
    let (_guard, root) = hall_with(&[]);
    let layout = Layout::at(root.clone());
    declare(
        &layout,
        vec![
            McpServerDef::new("linear", "http")
                .url("https://mcp.linear.app/mcp")
                .oauth(crate::domain::mcp::McpOauth::public("cid")),
        ],
    );
    crate::store::mcp_tokens::write(
        &layout,
        "linear",
        &linear_token("https://old.linear.app/mcp"),
    )
    .unwrap();

    let report = sync(&Ctx::new(root.clone()), &SyncInput::default()).unwrap();

    let warned: Vec<(&str, &str)> = report
        .warnings
        .iter()
        .map(|w| (w.code, w.subject.as_str()))
        .collect();
    assert_eq!(warned, [("sync.mcp_login_needed", "linear")]);
}

#[test]
fn sync_reports_a_token_file_it_cannot_read() {
    let (_guard, root) = hall_with(&[]);
    let layout = Layout::at(root.clone());
    declare(
        &layout,
        vec![
            McpServerDef::new("linear", "http")
                .url("https://mcp.linear.app/mcp")
                .oauth(crate::domain::mcp::McpOauth::public("cid")),
        ],
    );
    fs::write_sensitive_atomic(&layout.mcp_tokens_dir().join("linear.json"), b"not json").unwrap();

    let report = sync(&Ctx::new(root.clone()), &SyncInput::default()).unwrap();

    let warned: Vec<(&str, &str)> = report
        .warnings
        .iter()
        .map(|w| (w.code, w.subject.as_str()))
        .collect();
    assert_eq!(warned, [("mcp_tokens.unreadable", "linear")]);
}

#[path = "mcp/migration.rs"]
mod migration;

#[path = "mcp/order.rs"]
mod order;
