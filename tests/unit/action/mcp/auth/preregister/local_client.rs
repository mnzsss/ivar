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
        "acme-acme",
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
            client_id: "local-client".to_owned(),
            client_secret: Some("local-secret".to_owned()),
            auth_mode: AuthMode::ClientSecretPost,
        },
    )
    .unwrap();

    let result = preregister_if_needed(
        &layout,
        &manifest,
        Provider::ClaudeCode,
        &server,
        "acme-acme",
        None,
    )
    .unwrap();

    assert!(matches!(result.report, Preregistration::ReusedLocal));
    assert_eq!(result.client_id.as_deref(), Some("local-client"));
    assert_eq!(
        result.secret.map(|(_, s)| s).as_deref(),
        Some("local-secret")
    );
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

    let result = preregister_if_needed(
        &layout,
        &manifest,
        Provider::ClaudeCode,
        &server,
        "acme-acme",
        None,
    )
    .unwrap();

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
        "acme-acme",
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
        "acme-acme",
        Some(&endpoints),
    )
    .unwrap();

    assert!(matches!(result.report, Preregistration::RegisteredLocally));
    let local = mcp_clients::read(&layout, "acme").unwrap().unwrap();
    assert_eq!(local.client_id, "fresh-client");
    assert_eq!(local.client_secret.as_deref(), Some("shh"));
    assert_eq!(std::fs::read(root.join("ivar.json")).unwrap(), before);
}
