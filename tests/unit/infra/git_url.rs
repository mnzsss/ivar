#![allow(clippy::unwrap_used, clippy::expect_used)]

use rstest::rstest;

use super::*;

#[rstest]
#[case::token("https://s3cr3t@github.com/a/b.git", "https://***@github.com/a/b.git")]
#[case::user_and_password("https://me:s3cr3t@host/a.git", "https://***@host/a.git")]
#[case::at_sign_in_the_password("https://me:s3@cr3t@host/a.git", "https://***@host/a.git")]
#[case::upper_case_scheme("HTTPS://s3cr3t@host/a.git", "HTTPS://***@host/a.git")]
#[case::plain_http("http://s3cr3t@localhost:3000/a", "http://***@localhost:3000/a")]
#[case::ssh_password("ssh://git:s3cr3t@host/a.git", "ssh://***@host/a.git")]
#[case::slash_in_the_password("https://me:s3/cr3t@host/a.git", "https://***@host/a.git")]
#[case::slash_after_digits("https://me:12s/cr3t@host/a.git", "https://***@host/a.git")]
#[case::slash_and_at_sign("https://me:pa/s@s@host/a.git", "https://***@host/a.git")]
#[case::at_sign_after_the_host("https://me:pw@host/a@b", "https://***@host/a@b")]
#[case::inside_a_message(
    "fatal: unable to access 'https://s3cr3t@host/a.git/': 403",
    "fatal: unable to access 'https://***@host/a.git/': 403"
)]
#[case::two_addresses(
    "https://s3cr3t@one/a https://s3cr3t@two/b",
    "https://***@one/a https://***@two/b"
)]
fn a_credential_is_hidden(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(hide_credentials(text), expected);
    assert!(carries_credentials(text));
}

#[rstest]
#[case::https("https://github.com/acme/skills.git")]
#[case::scp("git@github.com:acme/skills.git")]
#[case::ssh("ssh://git@github.com/acme/skills.git")]
#[case::path("/srv/git/skills.git")]
#[case::at_sign_in_the_path("https://host/packages/@scope/name")]
#[case::port("https://host:8080/packages/@scope/name")]
#[case::ipv6("https://[::1]:8080/packages/@scope/name")]
fn an_address_without_a_credential_is_left_alone(#[case] url: &str) {
    assert_eq!(hide_credentials(url), url);
    assert!(!carries_credentials(url));
}

/// What git still needs stays: the user name of an SSH address is no secret.
#[rstest]
#[case::token("https://s3cr3t@github.com/a/b.git", "https://github.com/a/b.git")]
#[case::user_and_password("https://me:s3cr3t@host/a.git", "https://host/a.git")]
#[case::ssh_password("ssh://git:s3cr3t@host/a.git", "ssh://git@host/a.git")]
#[case::slash_in_the_password("https://me:s3/cr3t@host/a.git", "https://host/a.git")]
#[case::at_sign_after_the_host("https://me:pw@host/a@b", "https://host/a@b")]
#[case::ssh("ssh://git@host/a.git", "ssh://git@host/a.git")]
#[case::scp("git@github.com:a/b.git", "git@github.com:a/b.git")]
fn a_credential_is_dropped_from_an_address(#[case] url: &str, #[case] expected: &str) {
    assert_eq!(drop_credentials(url), expected);
}
