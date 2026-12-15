//! What a code exchange the server refuses for an unknown client returns.

use super::*;

/// Answers one request with `status` and `body`, after reading its headers.
fn answer_once(status: &'static str, body: &'static str) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let handle = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut content_length = 0;
        loop {
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            if line == "\r\n" {
                break;
            }
            if line.to_ascii_lowercase().starts_with("content-length:") {
                content_length = line.split(':').nth(1).unwrap().trim().parse().unwrap();
            }
        }
        let mut request_body = vec![0u8; content_length];
        reader.read_exact(&mut request_body).unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).unwrap();
    });
    (format!("http://127.0.0.1:{port}"), handle)
}

fn exchange_against(status: &'static str, body: &'static str) -> Failure {
    let (endpoint, handle) = answer_once(status, body);
    let failure = exchange_code(
        &endpoint,
        "c",
        "uri",
        &CodeVerifier("v".to_owned()),
        "id",
        None,
        AuthMode::None,
        None,
    )
    .unwrap_err();
    handle.join().unwrap();
    failure
}

#[test]
fn a_real_401_invalid_client_exchange_is_recognised() {
    let failure = exchange_against("401 Unauthorized", r#"{"error":"invalid_client"}"#);
    assert!(is_invalid_client(&failure), "{failure:?}");
}

#[test]
fn a_real_400_invalid_grant_exchange_is_not_an_unknown_client() {
    let failure = exchange_against("400 Bad Request", r#"{"error":"invalid_grant"}"#);
    assert!(!is_invalid_client(&failure), "{failure:?}");
}
