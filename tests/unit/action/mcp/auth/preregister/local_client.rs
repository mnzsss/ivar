//! The client this machine registers for itself when the manifest's
//! confidential client has no secret here.

use super::*;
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
fn a_found_secret_keeps_the_manifest_client_untouched() {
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

    assert!(matches!(result.report, Preregistration::Skipped));
    assert_eq!(result.client_id.as_deref(), Some("manifest-client"));
    assert_eq!(mcp_clients::read(&layout, "acme").unwrap(), None);
}
