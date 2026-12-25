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
#[case::at_sign_then_slash("https://me:ab@cd/ef@host/a", "https://***@host/a")]
#[case::at_sign_then_slash_over_ssh("ssh://git:p@ss/word@host:22/a", "ssh://***@host:22/a")]
#[case::leading_slash("https://me:/s3cr3t@host/a", "https://***@host/a")]
#[case::delimiter_in_the_password("https://me:s3,cr?t/x@host/a", "https://***@host/a")]
#[case::at_sign_after_the_host("https://me:pw@host/a@b", "https://***@host/a@b")]
#[case::scope_after_the_host(
    "https://me:pw@host/packages/@scope/name",
    "https://***@host/packages/@scope/name"
)]
#[case::home_folder_of_an_address(
    "https://me:pw@host/scm/~me@example.org/a.git",
    "https://***@host/scm/~me@example.org/a.git"
)]
#[case::at_sign_in_a_folder(
    "https://me:pw@host/~me@example.org/a",
    "https://***@host/~me@example.org/a"
)]
#[case::at_sign_in_a_folder_over_ssh("ssh://git:pw@host/~me@x.org/a", "ssh://***@host/~me@x.org/a")]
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
#[case::port_before_a_query("https://a.com:443?u=1/x@y")]
#[case::port_before_a_quote(r#"url="https://host:80",x/y@z"#)]
#[case::port_before_a_backtick("`https://host:80`,x/y@z")]
#[case::port_before_a_fragment("https://host:80#a/c@d")]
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
#[case::at_sign_then_slash("https://me:ab@cd/ef@host/a", "https://host/a")]
#[case::at_sign_then_slash_over_ssh("ssh://git:p@ss/word@host/a", "ssh://git@host/a")]
#[case::home_folder_of_an_address(
    "https://me:pw@host/scm/~me@example.org/a.git",
    "https://host/scm/~me@example.org/a.git"
)]
#[case::at_sign_in_a_folder(
    "https://me:pw@host/~me@example.org/a",
    "https://host/~me@example.org/a"
)]
#[case::at_sign_in_a_folder_over_ssh("ssh://git:pw@host/~me@x.org/a", "ssh://git@host/~me@x.org/a")]
#[case::ssh("ssh://git@host/a.git", "ssh://git@host/a.git")]
#[case::scp("git@github.com:a/b.git", "git@github.com:a/b.git")]
fn a_credential_is_dropped_from_an_address(#[case] url: &str, #[case] expected: &str) {
    assert_eq!(drop_credentials(url), expected);
}
