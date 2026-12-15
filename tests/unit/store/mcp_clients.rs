#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use super::*;
use crate::infra::fs;
use crate::test_support::utf8_temp_dir;

fn client() -> McpClient {
    McpClient {
        server_url: "https://mcp.figma.com/mcp".to_owned(),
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

/// A file written before clients recorded their URL still reads, and serves
/// any URL; a recorded URL serves only itself.
#[test]
fn a_client_is_read_for_the_url_it_was_registered_for() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    write(&layout, "figma", &client()).unwrap();

    assert_eq!(
        read_for(&layout, "figma", "https://mcp.figma.com/mcp").unwrap(),
        Some(client())
    );
    assert_eq!(
        read_for(&layout, "figma", "https://other.test/mcp").unwrap(),
        None
    );

    let legacy = r#"{"client_id":"c","client_secret":"s","auth_mode":"client-secret-post"}"#;
    fs::write_sensitive_atomic(
        &layout.mcp_clients_dir().join("figma.json"),
        legacy.as_bytes(),
    )
    .unwrap();
    let read_back = read_for(&layout, "figma", "https://other.test/mcp")
        .unwrap()
        .unwrap();
    assert_eq!(read_back.server_url, "");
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
    let fix = &failure.fix_actions[0].what;
    assert!(fix.contains(&format!("chmod 600 {path}")), "{fix}");
    assert!(fix.contains("ivar mcp auth figma"), "{fix}");
}

#[test]
fn an_unparsable_client_file_says_which_file_to_delete() {
    let (_dir, root) = utf8_temp_dir();
    let layout = Layout::at(root);
    write(&layout, "figma", &client()).unwrap();
    let path = layout.mcp_clients_dir().join("figma.json");
    std::fs::write(&path, "not json").unwrap();

    let failure = read(&layout, "figma").unwrap_err();
    assert_eq!(failure.code, "mcp_clients.unreadable");
    let fix = &failure.fix_actions[0].what;
    assert!(fix.contains(&format!("Delete {path}")), "{fix}");
    assert!(fix.contains("ivar mcp auth figma"), "{fix}");
}

#[test]
fn debug_never_prints_the_secret() {
    assert!(!format!("{:?}", client()).contains("local-secret"));
}
