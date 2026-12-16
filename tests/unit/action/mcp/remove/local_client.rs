//! `ivar mcp remove` deletes this machine's OAuth client.

use super::*;
use crate::infra::oauth::AuthMode;
use crate::store::mcp_clients;

#[test]
fn removing_a_server_deletes_this_machines_client() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());
    declare(&ctx, "x");
    let layout = Layout::at(root.clone());
    mcp_clients::write(
        &layout,
        "x",
        &mcp_clients::McpClient {
            server_url: String::new(),
            client_id: "c".to_owned(),
            client_secret: Some("s".to_owned()),
            auth_mode: AuthMode::ClientSecretPost,
        },
    )
    .unwrap();

    let report = remove(
        &ctx,
        &RemoveInput {
            name: "x".to_owned(),
        },
    )
    .unwrap();

    assert!(report.value.client_removed);
    assert_eq!(mcp_clients::read(&layout, "x").unwrap(), None);
    let text = human(&report.value);
    assert!(
        text.contains("Deleted this machine's OAuth client."),
        "{text}"
    );
}
