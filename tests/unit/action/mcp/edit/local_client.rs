//! `ivar mcp edit` deletes this machine's OAuth client when the origin changes.

use super::*;
use crate::infra::oauth::AuthMode;
use crate::store::mcp_clients;

fn store_client(root: &camino::Utf8PathBuf) {
    mcp_clients::write(
        &Layout::at(root.clone()),
        "x",
        &mcp_clients::McpClient {
            server_url: String::new(),
            client_id: "c".to_owned(),
            client_secret: Some("s".to_owned()),
            auth_mode: AuthMode::ClientSecretPost,
        },
    )
    .unwrap();
}

fn human(edited: &McpEdited) -> String {
    let mut out = Vec::new();
    edited.write_human(&mut out).unwrap();
    String::from_utf8(out).unwrap()
}

#[test]
fn an_edit_to_another_url_deletes_this_machines_client() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());
    add(&ctx, &http("x", "https://old.test/mcp")).unwrap();
    store_client(&root);

    let report = edit(&ctx, &to_url("x", "https://new.test/mcp")).unwrap();

    assert!(report.value.client_removed);
    assert_eq!(mcp_clients::read(&Layout::at(root), "x").unwrap(), None);
    let text = human(&report.value);
    assert!(
        text.contains("Deleted this machine's OAuth client."),
        "{text}"
    );
}

#[test]
fn an_unchanged_edit_keeps_this_machines_client() {
    let (_guard, root) = seeded_hall();
    let ctx = Ctx::new(root.clone());
    add(&ctx, &http("x", "https://same.test/mcp")).unwrap();
    store_client(&root);

    let report = edit(&ctx, &to_url("x", "https://same.test/mcp")).unwrap();

    assert!(!report.value.client_removed);
    assert!(mcp_clients::read(&Layout::at(root), "x").unwrap().is_some());
}
