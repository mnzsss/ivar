// tests/unit/providers/omp/auth.rs

use crate::providers::omp::auth::credential_id;

#[test]
fn credential_id_is_per_hall_and_outside_the_reserved_profile_prefix() {
    let id = credential_id("acme-linear");
    assert_eq!(id, "mcp_oauth_ivar:acme-linear");
    assert!(id.starts_with("mcp_oauth_"));
    assert!(!id.starts_with("mcp_oauth:profile:"));
}
