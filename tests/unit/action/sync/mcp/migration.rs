//! `sync` moves a confidential client out of `ivar.json` to this machine.

use super::*;
use crate::domain::mcp::{McpAuth, McpOauth};
use crate::store::mcp_clients;
use crate::store::mcp_secrets::McpSecrets;

#[test]
fn sync_moves_a_confidential_client_out_of_ivar_json() {
    let (_guard, root) = hall_with(&[]);
    let layout = Layout::at(root.clone());
    McpSecrets::set_and_write(&layout, "IVAR_MCP_ACME_FIGMA_SECRET", "s3cret").unwrap();
    declare(
        &layout,
        vec![
            McpServerDef::new("figma", "http")
                .url("https://mcp.figma.com/mcp")
                .oauth(McpOauth::new("cid", "IVAR_MCP_ACME_FIGMA_SECRET")),
        ],
    );
    let ctx = Ctx::new(root.clone());

    let report = sync(&ctx, &SyncInput::default()).unwrap();

    let after = Manifest::read(&layout).unwrap().unwrap();
    assert!(after.mcp_servers()[0].oauth.is_none());
    assert_eq!(after.mcp_servers()[0].auth, Some(McpAuth::Oauth));
    let local = mcp_clients::read(&layout, "figma").unwrap().unwrap();
    assert_eq!(local.client_id, "cid");
    assert_eq!(local.client_secret.as_deref(), Some("s3cret"));
    assert!(
        McpSecrets::read(&layout)
            .unwrap()
            .get("IVAR_MCP_ACME_FIGMA_SECRET")
            .is_none()
    );
    assert!(
        !report
            .warnings
            .iter()
            .any(|w| w.code == "sync.mcp_client_migration")
    );
}

/// A confidential client whose secret is not here stays: it is someone
/// else's, and `ivar mcp auth` registers this machine's own.
#[test]
fn sync_leaves_a_confidential_client_whose_secret_is_elsewhere() {
    let (_guard, root) = hall_with(&[]);
    let layout = Layout::at(root.clone());
    let oauth = McpOauth::new("cid", "IVAR_MCP_ACME_FIGMA_SECRET_ELSEWHERE_UNSET");
    declare(
        &layout,
        vec![
            McpServerDef::new("figma", "http")
                .url("https://mcp.figma.com/mcp")
                .oauth(oauth.clone()),
        ],
    );
    let ctx = Ctx::new(root.clone());

    sync(&ctx, &SyncInput::default()).unwrap();

    let after = Manifest::read(&layout).unwrap().unwrap();
    assert_eq!(after.mcp_servers()[0].oauth.as_ref(), Some(&oauth));
    assert_eq!(mcp_clients::read(&layout, "figma").unwrap(), None);
}

/// This machine's own client wins: sync drops the block and its orphaned
/// `mcp.env` line but leaves `mcp-clients/<server>.json` as it was.
#[test]
fn sync_keeps_this_machines_client_when_it_migrates() {
    let (_guard, root) = hall_with(&[]);
    let layout = Layout::at(root.clone());
    let own = mcp_clients::McpClient {
        server_url: "https://mcp.figma.com/mcp".to_owned(),
        client_id: "mine".to_owned(),
        client_secret: Some("my-secret".to_owned()),
        auth_mode: crate::infra::oauth::AuthMode::ClientSecretBasic,
    };
    mcp_clients::write(&layout, "figma", &own).unwrap();
    let path = layout.mcp_clients_dir().join("figma.json");
    let before = std::fs::read(&path).unwrap();
    McpSecrets::set_and_write(&layout, "IVAR_MCP_ACME_FIGMA_SECRET", "s3cret").unwrap();
    declare(
        &layout,
        vec![
            McpServerDef::new("figma", "http")
                .url("https://mcp.figma.com/mcp")
                .oauth(McpOauth::new("cid", "IVAR_MCP_ACME_FIGMA_SECRET")),
        ],
    );

    sync(&Ctx::new(root.clone()), &SyncInput::default()).unwrap();

    assert_eq!(std::fs::read(&path).unwrap(), before);
    let after = Manifest::read(&layout).unwrap().unwrap();
    assert!(after.mcp_servers()[0].oauth.is_none());
    assert_eq!(after.mcp_servers()[0].auth, Some(McpAuth::Oauth));
    let secrets = McpSecrets::read(&layout).unwrap();
    assert!(secrets.get("IVAR_MCP_ACME_FIGMA_SECRET").is_none());
}
