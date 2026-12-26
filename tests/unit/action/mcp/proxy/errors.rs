use super::*;

const LIST: &str = "{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"tools/list\"}\n";
const LOGIN: &str = "no usable token for `linear`: run `ivar mcp auth linear`";

pub(super) fn error_for(id: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32000,"message":message}})
}

pub(super) fn parsed(lines: &[String]) -> Vec<Value> {
    lines
        .iter()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn a_401_asks_again_with_the_rejected_token_and_repeats_the_request_once() {
    let upstream = Upstream::new(|request| {
        if sent(request, "Authorization") == Some("Bearer at-1") {
            Ok(reply(401, "application/json", ""))
        } else {
            Ok(json_reply(r#"{"jsonrpc":"2.0","id":7,"result":{}}"#))
        }
    });
    let tokens = FakeTokens::new(Some("at-1"), Some("at-2"));

    let out = run(LIST, &upstream, &tokens);

    assert_eq!(out, [r#"{"jsonrpc":"2.0","id":7,"result":{}}"#]);
    assert_eq!(tokens.asked(), [None, Some("at-1".to_owned())]);
    let seen = upstream.seen();
    assert_eq!(seen.len(), 2);
    assert_eq!(sent(&seen[1], "Authorization"), Some("Bearer at-2"));
    assert_eq!(seen[1].body, seen[0].body);
}

#[test]
fn a_second_401_is_one_error_naming_the_forced_login_and_no_third_attempt() {
    let upstream = Upstream::new(|_| Ok(reply(401, "application/json", "")));
    let tokens = FakeTokens::new(Some("at-1"), Some("at-2"));

    let out = run(LIST, &upstream, &tokens);

    assert_eq!(
        parsed(&out),
        [error_for(
            7,
            "the MCP server `linear` rejected a token that was just renewed: run `ivar mcp auth linear --force`"
        )]
    );
    assert_eq!(tokens.asked(), [None, Some("at-1".to_owned())]);
    assert_eq!(upstream.seen().len(), 2);
}

#[test]
fn a_401_with_no_newer_token_is_the_login_error_without_a_retry() {
    let upstream = Upstream::new(|_| Ok(reply(401, "application/json", "")));

    let out = run(LIST, &upstream, &FakeTokens::valid());

    assert_eq!(parsed(&out), [error_for(7, LOGIN)]);
    assert_eq!(upstream.seen().len(), 1);
}

/// What a 400 carrying a JSON-RPC error with `id` puts on stdout for `input`.
fn rejected_with_id(id: &str, input: &str) -> Vec<Value> {
    let body = format!(
        r#"{{"jsonrpc":"2.0","id":{id},"error":{{"code":-32022,"message":"Unsupported protocol version","data":{{"supported":["2025-06-18"]}}}}}}"#
    );
    let upstream = Upstream::new(move |_| Ok(reply(400, "application/json", &body)));
    parsed(&run(input, &upstream, &FakeTokens::valid()))
}

fn unsupported_version() -> Value {
    json!({"jsonrpc":"2.0","id":7,"error":{"code":-32022,"message":"Unsupported protocol version","data":{"supported":["2025-06-18"]}}})
}

#[test]
fn a_json_rpc_error_on_a_4xx_with_the_requests_id_is_the_same_value() {
    assert_eq!(rejected_with_id("7", LIST), [unsupported_version()]);
}

#[test]
fn a_json_rpc_error_on_a_4xx_with_a_null_id_answers_the_request() {
    assert_eq!(rejected_with_id("null", LIST), [unsupported_version()]);
}

#[test]
fn a_json_rpc_error_on_a_4xx_with_another_id_answers_the_request() {
    assert_eq!(
        rejected_with_id(r#""srv-1""#, LIST),
        [unsupported_version()]
    );
}

#[test]
fn a_json_rpc_error_on_a_4xx_to_a_notification_writes_nothing() {
    let out = rejected_with_id(
        "null",
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\"}\n",
    );

    assert!(out.is_empty(), "{out:?}");
}

#[test]
fn another_http_error_is_one_error_with_the_status_and_no_body_text() {
    let upstream =
        Upstream::new(|_| Ok(reply(500, "text/html", "<html>secret stack trace</html>")));

    let out = run(LIST, &upstream, &FakeTokens::valid());

    assert_eq!(
        parsed(&out),
        [error_for(7, "the MCP server `linear` answered HTTP 500")]
    );
}

#[test]
fn a_4xx_body_that_is_not_json_rpc_never_reaches_stdout() {
    let upstream = Upstream::new(|_| {
        Ok(reply(
            403,
            "application/json",
            r#"{"error":"insufficient_scope"}"#,
        ))
    });

    let out = run(LIST, &upstream, &FakeTokens::valid());

    assert_eq!(
        parsed(&out),
        [error_for(7, "the MCP server `linear` answered HTTP 403")]
    );
}

#[test]
fn a_failed_notification_writes_nothing() {
    let upstream = Upstream::new(|_| Ok(reply(500, "text/plain", "down")));

    let out = run(
        "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/cancelled\"}\n",
        &upstream,
        &FakeTokens::valid(),
    );

    assert!(out.is_empty(), "{out:?}");
    assert_eq!(upstream.seen().len(), 1);
}

#[test]
fn without_a_token_each_request_gets_the_login_error_and_nothing_is_sent() {
    let upstream = Upstream::new(|_| panic!("nothing may be sent without a token"));
    let input = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#,
        "\n",
    );

    let out = run(input, &upstream, &FakeTokens::new(None, None));

    assert_eq!(parsed(&out), [error_for(1, LOGIN), error_for(2, LOGIN)]);
    assert!(upstream.seen().is_empty());
}

struct Unrenewed;

impl TokenSource for Unrenewed {
    fn token(&self, _rejected: Option<&str>) -> Result<Option<String>, Failure> {
        Err(Failure::failed(
            "oauth.refresh_tokens_http",
            "token endpoint returned 503 Service Unavailable: unknown_error",
        ))
    }
}

#[test]
fn a_token_that_cannot_be_renewed_says_why_and_that_the_next_request_tries_again() {
    let upstream = Upstream::new(|_| panic!("nothing may be sent without a token"));

    let out = run(LIST, &upstream, &Unrenewed);

    assert_eq!(
        parsed(&out),
        [error_for(
            7,
            "could not obtain or renew the token for `linear` (oauth.refresh_tokens_http: token endpoint returned 503 Service Unavailable: unknown_error): the next request tries again; if it keeps failing, run `ivar mcp auth linear --force`"
        )]
    );
    assert!(upstream.seen().is_empty());
}

#[test]
fn a_stream_that_ends_without_the_reply_is_answered_with_an_error() {
    let upstream = Upstream::new(|_| {
        Ok(reply(
            200,
            "text/event-stream",
            &format!("data: {NOTE}\n\n"),
        ))
    });

    let out = run(LIST, &upstream, &FakeTokens::valid());

    assert_eq!(out.len(), 2);
    assert_eq!(out[0], NOTE);
    assert_eq!(
        parsed(&out)[1],
        error_for(
            7,
            "the MCP server `linear` closed the response without answering"
        )
    );
}

#[test]
fn a_request_that_gets_no_response_is_one_error() {
    let upstream = Upstream::new(|_| {
        Err(Failure::failed(
            "mcp_proxy.request_failed",
            "the request to the MCP server failed: connection refused",
        ))
    });

    let out = run(LIST, &upstream, &FakeTokens::valid());

    assert_eq!(
        parsed(&out),
        [error_for(
            7,
            "the request to the MCP server failed: connection refused"
        )]
    );
}

/// A hall token source of a server that declares no login: the stored key is
/// gone once the server rejects it.
struct Keyed(Option<&'static str>);

impl TokenSource for Keyed {
    fn token(&self, rejected: Option<&str>) -> Result<Option<String>, Failure> {
        Ok(self.0.filter(|_| rejected.is_none()).map(str::to_owned))
    }

    fn login_required(&self) -> bool {
        false
    }
}

#[rstest::rstest]
#[case::rejected_key(Keyed(Some("key")), 2)]
#[case::no_key(Keyed(None), 1)]
fn a_401_of_a_server_with_no_login_names_the_login_and_the_key(
    #[case] tokens: Keyed,
    #[case] requests: usize,
) {
    let upstream = Upstream::new(|_| Ok(reply(401, "application/json", "")));

    let out = run(LIST, &upstream, &tokens);

    assert_eq!(
        parsed(&out),
        [error_for(
            7,
            &format!("{LOGIN} or `ivar mcp auth linear --token-stdin`")
        )]
    );
    assert_eq!(upstream.seen().len(), requests);
}
