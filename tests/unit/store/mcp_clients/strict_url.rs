#![allow(clippy::unwrap_used)]

use super::*;
use crate::infra::fs;
use crate::test_support::utf8_temp_dir;

/// A file written before clients were bound to a URL is not reused.
#[test]
fn a_client_without_a_server_url_is_not_reused() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    fs::ensure_dir(&layout.mcp_clients_dir()).unwrap();
    fs::write_sensitive_atomic(
        &layout.mcp_clients_dir().join("figma.json"),
        br#"{"client_id":"old","client_secret":"s","auth_mode":"client-secret-post"}"#,
    )
    .unwrap();

    assert_eq!(
        read_for(&layout, "figma", "https://mcp.figma.com/mcp").unwrap(),
        None
    );
}
