//! The time limit of a client registration.

#![allow(clippy::unwrap_used)]

use std::net::TcpListener;
use std::time::Instant;

use super::*;

#[test]
fn a_registration_gives_up_on_a_server_that_does_not_answer() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/register", listener.local_addr().unwrap());
    let budget = Duration::from_millis(300);
    let started = Instant::now();

    let failure = register_client_within(&endpoint, "http://127.0.0.1:1/callback", "ivar", budget)
        .unwrap_err();

    let elapsed = started.elapsed();
    assert!(elapsed <= budget + Duration::from_secs(1), "{elapsed:?}");
    assert_eq!(failure.code, "mcp_oauth.register_client");
    assert!(
        failure.what.ends_with("no answer within 300ms"),
        "{}",
        failure.what
    );
}
