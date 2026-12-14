#![allow(clippy::unwrap_used, clippy::expect_used)]

use rstest::rstest;

use super::*;

#[rstest]
#[case::the_mcp_endpoint("https://mcp.slack.com/mcp", true)]
#[case::the_bare_origin("https://mcp.slack.com", true)]
#[case::a_query("https://mcp.slack.com?team=T1", true)]
#[case::a_host_that_only_starts_like_slack("https://mcp.slack.com.evil.example/mcp", false)]
#[case::another_host("https://mcp.linear.app/mcp", false)]
#[case::plain_http("http://mcp.slack.com/mcp", false)]
fn is_slack_matches_only_slacks_mcp_origin(#[case] url: &str, #[case] expected: bool) {
    assert_eq!(is_slack(url), expected);
}

#[test]
fn the_redirect_uri_is_claude_codes_loopback_callback_on_the_partner_port() {
    assert_eq!(
        REDIRECT_URI,
        format!("http://localhost:{CALLBACK_PORT}/callback")
    );
    assert_eq!(PARTNER_CLIENT_ID, "1601185624273.8899143856786");
}
