//! `sync` migrates a confidential client only once `.gitignore` keeps
//! `.ivar/secrets/` out of git.

use super::*;
use crate::domain::mcp::McpOauth;
use crate::store::mcp_clients;
use crate::store::mcp_secrets::McpSecrets;

#[test]
fn sync_writes_the_gitignore_before_it_migrates_a_client() {
    let (_guard, root) = hall_with(&[]);
    let layout = Layout::at(root.clone());
    std::fs::remove_file(root.join(".gitignore")).unwrap();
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

    assert!(mcp_clients::read(&layout, "figma").unwrap().is_some());
    let gitignore = std::fs::read_to_string(root.join(".gitignore")).unwrap();
    assert!(
        gitignore.lines().any(|line| line == ".ivar/*"),
        "{gitignore}"
    );
}
