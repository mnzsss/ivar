//! What an endpoint that fails says.

use super::*;

#[test]
fn one_unreadable_location_outweighs_the_others_holding_nothing() {
    let failure = endpoints_from_challenge("https://mcp.example.com/v1", "", &|url| {
        if url.ends_with("/v1") {
            Err(Failure::failed("mcp_oauth.discover_metadata", "HTTP 503"))
        } else {
            Ok(None)
        }
    })
    .unwrap_err();

    assert_eq!(failure.code, "mcp_oauth.discover_metadata");
}
