//! The client this machine registers for itself when the manifest's
//! confidential client has no secret here.

use super::*;
use crate::domain::mcp::McpAuth;
use crate::store::mcp_clients;

/// The reported bug: a hall cloned with a confidential client in
/// `ivar.json` and no secret on this machine. ivar must register a client
/// for this machine instead of failing with `mcp.missing_client_secret_env`.
#[test]
fn a_manifest_client_without_its_secret_here_leads_to_a_registration_not_an_error() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let server = McpServerDef::new("acme", "http")
        .url("https://mcp.acme.test/mcp")
        .oauth(McpOauth::new(
            "someone-elses-client",
            "IVAR_MCP_AUTH_TEST_DOES_NOT_EXIST_UNSET",
        ));
    declare_server(&root, server.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    // Nothing listens on port 9: the registration is attempted and refused.
    let mut endpoints = prisda_endpoints(Some("http://127.0.0.1:9/register"));
    endpoints.client_id_metadata_document_supported = false;

    let refused = preregister_if_needed(
        &layout,
        &manifest,
        Provider::ClaudeCode,
        &server,
        Some(&endpoints),
    )
    .expect_err("the stub registration endpoint refuses");

    assert_eq!(refused.failure.code, "mcp_oauth.register_client");
    assert_eq!(Manifest::read(&layout).unwrap().unwrap(), manifest);
}

#[test]
fn a_local_client_wins_over_the_manifest_client() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let server = McpServerDef::new("acme", "http")
        .url("https://mcp.acme.test/mcp")
        .oauth(McpOauth::new(
            "manifest-client",
            "IVAR_MCP_ACME_ACME_SECRET",
        ));
    declare_server(&root, server.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    mcp_clients::write(
        &layout,
        "acme",
        &mcp_clients::McpClient {
            server_url: "https://mcp.acme.test/mcp".to_owned(),
            client_id: "local-client".to_owned(),
            client_secret: Some("local-secret".to_owned()),
            auth_mode: AuthMode::ClientSecretPost,
        },
    )
    .unwrap();

    let result =
        preregister_if_needed(&layout, &manifest, Provider::ClaudeCode, &server, None).unwrap();

    assert!(matches!(result.report, Preregistration::ReusedLocal));
    assert_eq!(result.client_id.as_deref(), Some("local-client"));
    assert_eq!(result.secret.as_deref(), Some("local-secret"));
    assert_eq!(result.auth_mode, AuthMode::ClientSecretPost);
}

#[test]
fn a_manifest_client_whose_secret_is_here_moves_to_this_machine() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    McpSecrets::set_and_write(&layout, "IVAR_MCP_ACME_ACME_SECRET", "s3cret").unwrap();
    let server = McpServerDef::new("acme", "http")
        .url("https://mcp.acme.test/mcp")
        .oauth(McpOauth::new(
            "manifest-client",
            "IVAR_MCP_ACME_ACME_SECRET",
        ));
    declare_server(&root, server.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();

    let result =
        preregister_if_needed(&layout, &manifest, Provider::ClaudeCode, &server, None).unwrap();

    assert!(matches!(result.report, Preregistration::Migrated));
    assert_eq!(result.client_id.as_deref(), Some("manifest-client"));
    let local = mcp_clients::read(&layout, "acme").unwrap().unwrap();
    assert_eq!(local.client_id, "manifest-client");
    assert_eq!(local.client_secret.as_deref(), Some("s3cret"));
    let after = Manifest::read(&layout).unwrap().unwrap();
    assert!(after.mcp_servers()[0].oauth.is_none());
    // Still a login server: the proxy keeps asking for a token.
    assert_eq!(after.mcp_servers()[0].auth, Some(McpAuth::Oauth));
    assert!(
        McpSecrets::read(&layout)
            .unwrap()
            .get("IVAR_MCP_ACME_ACME_SECRET")
            .is_none()
    );
}

/// Answer one dynamic client registration with a confidential client.
fn confidential_registrar() -> String {
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = v.trim().parse().unwrap();
            }
            if line.trim().is_empty() {
                break;
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        let reply = r#"{"client_id":"fresh-client","client_secret":"shh","token_endpoint_auth_method":"client_secret_post"}"#;
        write!(
            stream,
            "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        )
        .unwrap();
    });
    format!("http://127.0.0.1:{port}/register")
}

#[test]
fn a_fresh_confidential_registration_stays_on_this_machine() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let server = McpServerDef::new("acme", "http").url("https://mcp.acme.test/mcp");
    declare_server(&root, server.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let mut endpoints = prisda_endpoints(Some(&confidential_registrar()));
    endpoints.client_id_metadata_document_supported = false;

    let result = preregister_if_needed(
        &layout,
        &manifest,
        Provider::ClaudeCode,
        &server,
        Some(&endpoints),
    )
    .unwrap();

    assert!(matches!(result.report, Preregistration::RegisteredLocally));
    let local = mcp_clients::read(&layout, "acme").unwrap().unwrap();
    assert_eq!(local.client_id, "fresh-client");
    assert_eq!(local.client_secret.as_deref(), Some("shh"));
    let after = Manifest::read(&layout).unwrap().unwrap();
    assert!(after.mcp_servers()[0].oauth.is_none());
    assert_eq!(after.mcp_servers()[0].auth, Some(McpAuth::Oauth));
    assert!(
        McpSecrets::read(&layout)
            .unwrap()
            .get("IVAR_MCP_ACME_ACME_SECRET")
            .is_none()
    );
}

/// The reported bug's success path: the manifest's confidential client has
/// no secret here, the server registers one for this machine, and it lands in
/// `mcp-clients/` while `ivar.json` stays byte for byte as it was.
#[test]
fn a_manifest_client_without_its_secret_here_gets_this_machines_own_client() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let server = McpServerDef::new("acme", "http")
        .url("https://mcp.acme.test/mcp")
        .oauth(McpOauth::new(
            "someone-elses-client",
            "IVAR_MCP_AUTH_TEST_DOES_NOT_EXIST_UNSET",
        ));
    declare_server(&root, server.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    let before = std::fs::read(root.join("ivar.json")).unwrap();
    let mut endpoints = prisda_endpoints(Some(&confidential_registrar()));
    endpoints.client_id_metadata_document_supported = false;

    let result = preregister_if_needed(
        &layout,
        &manifest,
        Provider::ClaudeCode,
        &server,
        Some(&endpoints),
    )
    .unwrap();

    assert!(matches!(result.report, Preregistration::RegisteredLocally));
    let local = mcp_clients::read(&layout, "acme").unwrap().unwrap();
    assert_eq!(local.client_id, "fresh-client");
    assert_eq!(local.client_secret.as_deref(), Some("shh"));
    assert_eq!(std::fs::read(root.join("ivar.json")).unwrap(), before);
}

/// A local client is bound to the URL it was registered for: after the
/// server's `url` changes it is not reused, so a new one is registered.
#[test]
fn a_local_client_stored_for_another_url_is_not_reused() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let server = McpServerDef::new("acme", "http").url("https://mcp.acme.test/mcp");
    declare_server(&root, server.clone());
    let manifest = Manifest::read(&layout).unwrap().unwrap();
    mcp_clients::write(
        &layout,
        "acme",
        &mcp_clients::McpClient {
            server_url: "https://old.acme.test/mcp".to_owned(),
            client_id: "old-client".to_owned(),
            client_secret: Some("old-secret".to_owned()),
            auth_mode: AuthMode::ClientSecretPost,
        },
    )
    .unwrap();

    let result =
        preregister_if_needed(&layout, &manifest, Provider::ClaudeCode, &server, None).unwrap();

    assert!(matches!(result.report, Preregistration::NotNeeded));
    assert_eq!(result.client_id, None);
}

/// A client registered for this machine records the URL it serves.
#[test]
fn a_client_registered_for_this_machine_records_its_server_url() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root.clone());
    let server = McpServerDef::new("acme", "http").url("https://mcp.acme.test/mcp");
    let endpoints = prisda_endpoints(Some(&confidential_registrar()));

    register_local(&layout, &server, Some(&endpoints)).unwrap();

    let local = mcp_clients::read(&layout, "acme").unwrap().unwrap();
    assert_eq!(local.server_url, "https://mcp.acme.test/mcp");
}

/// The fix of a server with no registration endpoint names what to change.
fn no_registration_fix(layout: &Layout, server: &McpServerDef) -> String {
    let refused = register_local(layout, server, None).unwrap_err();
    assert_eq!(refused.failure.code, "mcp.no_registration_endpoint");
    refused.failure.fix_actions[0].what.clone()
}

#[test]
fn no_registration_endpoint_points_at_the_local_client_when_there_is_one() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let server = McpServerDef::new("acme", "http")
        .url("https://mcp.acme.test/mcp")
        .oauth(McpOauth::new(
            "manifest-client",
            "IVAR_MCP_ACME_ACME_SECRET",
        ));
    mcp_clients::write(
        &layout,
        "acme",
        &mcp_clients::McpClient {
            server_url: "https://mcp.acme.test/mcp".to_owned(),
            client_id: "refused-client".to_owned(),
            client_secret: Some("s".to_owned()),
            auth_mode: AuthMode::ClientSecretPost,
        },
    )
    .unwrap();

    let fix = no_registration_fix(&layout, &server);

    assert!(fix.contains(".ivar/secrets/mcp-clients/acme.json"), "{fix}");
}

#[test]
fn no_registration_endpoint_names_the_secret_variable_without_a_local_client() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let server = McpServerDef::new("acme", "http")
        .url("https://mcp.acme.test/mcp")
        .oauth(McpOauth::new(
            "manifest-client",
            "IVAR_MCP_ACME_ACME_SECRET",
        ));

    let fix = no_registration_fix(&layout, &server);

    assert!(fix.contains("`IVAR_MCP_ACME_ACME_SECRET`"), "{fix}");
    assert!(!fix.contains("mcp-clients"), "{fix}");
}

#[test]
fn no_registration_endpoint_points_at_the_server_without_a_client() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let server = McpServerDef::new("acme", "http").url("https://mcp.acme.test/mcp");

    let fix = no_registration_fix(&layout, &server);

    assert!(fix.contains("`acme`'s `oauth` block"), "{fix}");
}

/// After a migration the manifest keeps only `auth: oauth`: the fix names the
/// refused local client and the operator, never an `oauth` block to declare.
#[test]
fn no_registration_endpoint_after_a_migration_names_the_operator() {
    let (_guard, root) = seeded_hall();
    let layout = Layout::at(root);
    let server = McpServerDef::new("acme", "http")
        .url("https://mcp.acme.test/mcp")
        .auth(McpAuth::Oauth);
    mcp_clients::write(
        &layout,
        "acme",
        &mcp_clients::McpClient {
            server_url: "https://mcp.acme.test/mcp".to_owned(),
            client_id: "migrated-client".to_owned(),
            client_secret: Some("s".to_owned()),
            auth_mode: AuthMode::ClientSecretPost,
        },
    )
    .unwrap();

    let fix = no_registration_fix(&layout, &server);

    assert!(fix.contains("operator"), "{fix}");
    // No shared client remains after a migration, so none is offered.
    assert!(!fix.contains("shared client"), "{fix}");
}
