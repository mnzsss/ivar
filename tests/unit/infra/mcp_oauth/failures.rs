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

#[test]
fn a_refused_registration_quotes_nothing_of_the_response_but_a_standard_code() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/register", listener.local_addr().unwrap());
    thread::spawn(move || {
        let mut request = BufReader::new(listener.accept().unwrap().0);
        // Read whole first: closing on unread bytes resets the connection.
        let mut length = 0;
        let mut line = String::new();
        while request.read_line(&mut line).unwrap() > 2 {
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                length = value.trim().parse().unwrap();
            }
            line.clear();
        }
        request.read_exact(&mut vec![0; length]).unwrap();
        let body = r#"{"error":"invalid_redirect_uri","error_description":"sk-fake-secret"}"#;
        write!(
            request.get_mut(),
            "HTTP/1.1 400 Bad Request\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
    });

    let failure = register_client(&endpoint, "http://127.0.0.1:1/callback", "ivar").unwrap_err();

    let rendered = format!("{failure:?}");
    assert!(!rendered.contains("sk-fake-secret"), "{rendered}");
    assert!(
        failure
            .what
            .ends_with("400 Bad Request: invalid_redirect_uri"),
        "{}",
        failure.what
    );
}

#[test]
fn a_refused_address_is_not_taken_for_a_server_without_metadata() {
    let failure = endpoints_from_challenge("https://mcp.example.com/v1", "", &|_| {
        Ok(Some(
            r#"{"authorization_servers":["file:///etc"]}"#.to_owned(),
        ))
    })
    .unwrap_err();

    // `ivar mcp auth` reads only `discover_resource_metadata` as "no login".
    assert_eq!(failure.code, "mcp_oauth.endpoint_refused");
}
