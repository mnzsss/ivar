#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use super::*;
use crate::infra::{fs, json};
use crate::test_support::utf8_temp_dir;

// ---------------------------------------------------------------------------
// has_tokens (preserved from Wave 1)
// ---------------------------------------------------------------------------

#[test]
fn absent_file_has_no_tokens() {
    let (_dir, root) = utf8_temp_dir();

    assert!(!has_tokens_under(&root, "acme-figma").unwrap());
}

#[test]
fn a_server_with_a_tokens_object_is_authenticated() {
    let (_dir, root) = utf8_temp_dir();
    let path = store_path(&root);
    json::write_canonical(
        &path,
        &serde_json::json!({
            "acme-figma": { "tokens": { "accessToken": "abc", "refreshToken": "def" } },
        }),
    )
    .unwrap();

    assert!(has_tokens_under(&root, "acme-figma").unwrap());
}

#[test]
fn a_server_present_but_without_tokens_is_not_authenticated() {
    let (_dir, root) = utf8_temp_dir();
    let path = store_path(&root);
    json::write_canonical(
        &path,
        &serde_json::json!({
            "acme-figma": {},
        }),
    )
    .unwrap();

    assert!(!has_tokens_under(&root, "acme-figma").unwrap());
}

#[test]
fn a_different_servers_tokens_do_not_leak_onto_this_one() {
    let (_dir, root) = utf8_temp_dir();
    let path = store_path(&root);
    json::write_canonical(
        &path,
        &serde_json::json!({
            "acme-linear": { "tokens": { "accessToken": "abc" } },
        }),
    )
    .unwrap();

    assert!(!has_tokens_under(&root, "acme-figma").unwrap());
}

#[test]
fn auth_path_under_joins_the_opencode_store_filename() {
    let root = camino::Utf8PathBuf::from("/data");
    assert_eq!(
        store_path(&root),
        camino::Utf8PathBuf::from("/data/opencode/mcp-auth.json")
    );
}

// ---------------------------------------------------------------------------
// has_tokens: tokens with null value is not authenticated
// ---------------------------------------------------------------------------

#[test]
fn a_null_tokens_value_is_not_authenticated() {
    let (_dir, root) = utf8_temp_dir();
    let path = store_path(&root);
    json::write_canonical(
        &path,
        &serde_json::json!({
            "acme-figma": { "tokens": null },
        }),
    )
    .unwrap();

    assert!(!has_tokens_under(&root, "acme-figma").unwrap());
}

#[test]
fn a_non_object_tokens_value_is_not_authenticated() {
    let (_dir, root) = utf8_temp_dir();
    let path = store_path(&root);
    json::write_canonical(
        &path,
        &serde_json::json!({
            "acme-figma": { "tokens": "not-a-token-object" },
        }),
    )
    .unwrap();

    assert!(!has_tokens_under(&root, "acme-figma").unwrap());
}

// ---------------------------------------------------------------------------
// read_map_under: absent store returns empty map
// ---------------------------------------------------------------------------

#[test]
fn read_map_under_returns_empty_for_absent_file() {
    let (_dir, root) = utf8_temp_dir();
    let map = read_map_under(&root).unwrap();
    assert!(map.is_empty());
}

// ---------------------------------------------------------------------------
// Task 09 Additions
// ---------------------------------------------------------------------------

/// The diagnostic this returns is the one `dispatch.rs` returned before the
/// cutover, character for character. It is the only honest answer OpenCode
/// gives, and rewording it would be a regression a passing test would hide.
#[test]
fn verify_authenticated_preserves_the_existing_diagnostic() {
    let (_guard, root) = crate::test_support::hall_root();

    let err = verify_authenticated_under(&root, "acme-figma").unwrap_err();

    assert_eq!(err.code, "mcp.auth_not_verified");
    assert!(
        err.what.contains("`opencode mcp auth acme-figma` exited 0"),
        "what was: {}",
        err.what
    );
    assert_eq!(
        err.expected.as_deref(),
        Some("a `tokens` entry for this server in OpenCode's mcp-auth.json")
    );
    assert!(err.fix_actions.iter().any(|f| f.code == "mcp.retry_auth"));
}

use crate::domain::mcp::CredentialState;

// -- credential_state_under ------------------------------------------------

#[test]
fn opencode_absent_store_returns_missing() {
    let (_dir, root) = utf8_temp_dir();
    let state = credential_state_under(&root, "acme-figma", 1_700_000_000.0);
    assert_eq!(state, CredentialState::Missing);
}

#[test]
fn opencode_unparseable_store_returns_unknown() {
    let (_dir, root) = utf8_temp_dir();
    let path = store_path(&root);
    fs::ensure_dir(path.parent().unwrap()).unwrap();
    fs::write_text(&path, "invalid json").unwrap();
    let state = credential_state_under(&root, "acme-figma", 1_700_000_000.0);
    assert_eq!(state, CredentialState::Unknown);
}

#[test]
fn opencode_entry_without_tokens_returns_missing() {
    let (_dir, root) = utf8_temp_dir();
    let path = store_path(&root);
    json::write_canonical(
        &path,
        &serde_json::json!({
            "acme-figma": { "serverUrl": "https://mcp.figma.com/mcp" }
        }),
    )
    .unwrap();
    let state = credential_state_under(&root, "acme-figma", 1_700_000_000.0);
    assert_eq!(state, CredentialState::Missing);
}

#[test]
fn opencode_empty_access_token_returns_missing() {
    let (_dir, root) = utf8_temp_dir();
    let path = store_path(&root);
    json::write_canonical(
        &path,
        &serde_json::json!({
            "acme-figma": {
                "tokens": {
                    "accessToken": "",
                    "refreshToken": "refresh-token"
                }
            }
        }),
    )
    .unwrap();
    let state = credential_state_under(&root, "acme-figma", 1_700_000_000.0);
    assert_eq!(state, CredentialState::Missing);
}

#[test]
fn opencode_unexpired_tokens_returns_authenticated() {
    let (_dir, root) = utf8_temp_dir();
    let path = store_path(&root);
    json::write_canonical(
        &path,
        &serde_json::json!({
            "acme-figma": {
                "tokens": {
                    "accessToken": "valid-token",
                    "expiresAt": 1_800_000_000.0
                }
            }
        }),
    )
    .unwrap();
    let state = credential_state_under(&root, "acme-figma", 1_700_000_000.0);
    assert_eq!(state, CredentialState::Authenticated);
}

#[test]
fn opencode_tokens_without_expiry_returns_authenticated() {
    let (_dir, root) = utf8_temp_dir();
    let path = store_path(&root);
    json::write_canonical(
        &path,
        &serde_json::json!({
            "acme-figma": {
                "tokens": {
                    "accessToken": "valid-token"
                }
            }
        }),
    )
    .unwrap();
    let state = credential_state_under(&root, "acme-figma", 1_700_000_000.0);
    assert_eq!(state, CredentialState::Authenticated);
}

#[test]
fn opencode_expired_tokens_with_refresh_returns_expired() {
    let (_dir, root) = utf8_temp_dir();
    let path = store_path(&root);
    json::write_canonical(
        &path,
        &serde_json::json!({
            "acme-figma": {
                "tokens": {
                    "accessToken": "old-token",
                    "refreshToken": "refresh-token",
                    "expiresAt": 1_600_000_000.0
                }
            }
        }),
    )
    .unwrap();
    let state = credential_state_under(&root, "acme-figma", 1_700_000_000.0);
    assert_eq!(state, CredentialState::Expired);
}

#[test]
fn opencode_expired_tokens_without_refresh_returns_missing() {
    let (_dir, root) = utf8_temp_dir();
    let path = store_path(&root);
    json::write_canonical(
        &path,
        &serde_json::json!({
            "acme-figma": {
                "tokens": {
                    "accessToken": "old-token",
                    "expiresAt": 1_600_000_000.0
                }
            }
        }),
    )
    .unwrap();
    let state = credential_state_under(&root, "acme-figma", 1_700_000_000.0);
    assert_eq!(state, CredentialState::Missing);
}
