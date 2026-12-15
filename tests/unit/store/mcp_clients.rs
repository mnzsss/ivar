#![allow(clippy::unwrap_used, clippy::expect_used)]

use super::*;
use crate::infra::fs;
use crate::test_support::utf8_temp_dir;

fn client() -> McpClient {
    McpClient {
        client_id: "local-client".to_owned(),
        client_secret: Some("local-secret".to_owned()),
        auth_mode: AuthMode::ClientSecretPost,
    }
}

#[test]
fn a_written_client_reads_back_from_an_owner_only_file() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);

    write(&layout, "figma", &client()).unwrap();

    assert_eq!(read(&layout, "figma").unwrap(), Some(client()));
    let path = layout.mcp_clients_dir().join("figma.json");
    assert_eq!(fs::unix_mode(&path).unwrap().unwrap() & 0o777, 0o600);
}

#[test]
fn no_file_reads_as_no_client() {
    let (_dir, root) = utf8_temp_dir();
    assert_eq!(read(&Layout::at(root), "figma").unwrap(), None);
}

#[test]
fn remove_deletes_the_client_and_reports_it() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    write(&layout, "figma", &client()).unwrap();

    assert!(remove(&layout, "figma").unwrap());
    assert!(!remove(&layout, "figma").unwrap());
    assert_eq!(read(&layout, "figma").unwrap(), None);
}

#[cfg(unix)]
#[test]
fn a_client_file_others_can_read_is_refused() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    write(&layout, "figma", &client()).unwrap();
    let path = layout.mcp_clients_dir().join("figma.json");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

    let failure = read(&layout, "figma").unwrap_err();
    assert_eq!(failure.code, "mcp_clients.insecure_mode");
}

#[test]
fn debug_never_prints_the_secret() {
    assert!(!format!("{:?}", client()).contains("local-secret"));
}
